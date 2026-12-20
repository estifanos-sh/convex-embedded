import { api } from "$convex/_generated/api";
import type { Id } from "$convex/_generated/dataModel";
import type {
  ConvexEmbeddedClient,
  ConvexEmbeddedUploadFetch,
  PeerRoom,
} from "@estifanos-sh/convex-embedded/native";
import type { ConnectionState } from "convex/browser";
import type { FunctionArgs, FunctionReference, FunctionReturnType } from "convex/server";
import { Dimensions, Linking, Platform } from "react-native";

import type { Account } from "./account";
import type { Bodies } from "./bodies";
import { decodeUploaded } from "../../lib/blocks";
import type { Block, Body } from "./body";
import type { Lead } from "./lead";
import { device } from "./device";
import { decodeRequest, invite, state, unlock } from "./keys";
import type { Joins } from "../../lib/joins";
import type { Peers } from "../../lib/peers";
import type { Navigator } from "./navigator";
import { wideWidth } from "./theme";

import { decodeInvite } from "../../lib/invite";
import { solid } from "../../lib/kinds";
import { Signal } from "../../lib/signal";
import { body, decodePageId, readable, spaceName, title, type Space } from "../../lib/workspace";

/**
 * What a `convex-embedded-demo://drill/<steps>` link asks the app to do by itself, through the
 * owners a person's keys drive, so a simulator or emulator run with no hand on it shows the
 * editor's writes, as the Swift and Android apps' drills do (`demos/notes/swift/Notes/Drill.swift`):
 * `name:<name>` creates the account `name` unless signed in as it; `space:<kind>` makes a `shared` or `private` space, unnamed and empty;
 * `join:<text>` opens an invite link's text, as its link would; `request` logs the text a locked
 * device asks one of its account's devices to scan, and `unlock:<text>` gives a text to
 * `keys.unlock`, as a scan does; `invite:<space>` logs `drill invite <text>`, the text of an
 * editor's link to the space of that name, and `accept:<text>` opens such a text and joins,
 * logging `drill accept ok`; `dump` logs each shared space's pages, each its title and its
 * blocks' text; `write:<title>:<text>` makes a page of that title in the first shared space and
 * writes `text` into its one block a key at a time;
 * `made:<kind>|<name>` makes a space of that kind and name; `page:<space>|<title>|<text>` a page in
 * the space of that name, its one block `text`; `open:<title>` opens the shared page of that title;
 * `unlocked` waits for this device's keys unlocked, `idle` for the socket open and no write
 * unsettled, `offline` for the socket lost, `linked` for a link to another device and a room this one is
 * seated in, `roomed` for a room that seats another user; `exchange:<mine>|<theirs>|<n>|<ms>` appends `n` letters to the
 * first block of `mine` while it watches `theirs`' (`#exchange`), as the Swift app's does;
 * `burst:<page>:<text>` types `text` at the end of the page's last block of
 * text, a key a frame, waiting for no write; `enter:<page>:<text>`
 * opens it, presses Enter at the end of its title and types `text` on the line that opens there, a
 * key a frame, all in the one field ({@link Lead}); `merge:<page>:<at>` presses Enter at `at` in the
 * line under the title and Backspace at the start of the block that splits off. Steps are joined by
 * `,`, the text percent-encoded; a page step waits for the workspace to hold the page. An iOS
 * simulator, which opens no link without a tap, passes the steps as the launch argument
 * `-drill <steps>`.
 */
export class Drill {
  /** The spaces the workspace holds, as its sidebar last read them; empty while signed out. */
  readonly spaces = new Signal<readonly Space[]>([]);
  #last: Promise<void> = Promise.resolve();
  #launched = false;
  /** The pages `open` found, by title. */
  readonly #titles = new Map<string, { space: Id<"spaces">; page: Id<"pages"> }>();
  /** The subscriptions the drill holds for the app's life, as its screens hold theirs. */
  readonly #held: Array<() => void> = [];

  constructor(
    private readonly client: ConvexEmbeddedClient,
    private readonly upload: ConvexEmbeddedUploadFetch,
    private readonly account: Account,
    private readonly navigator: Navigator,
    private readonly joins: Joins,
    private readonly peers: Peers,
  ) {}

  /**
   * Runs the link's steps after those of every link before it, logging `drill <step> done` after
   * each; a link that is no drill is ignored.
   */
  follow(url: string | null | undefined, bodies: Bodies): void {
    const steps = /^[a-z-]+:\/\/drill\/(.+)$/.exec(url ?? "")?.[1];
    if (steps === undefined) return;
    this.#last = this.#last.then(async () => {
      for (const step of steps.split(",")) {
        const parts = step.split(":").map(decodeURIComponent);
        await this.#step(parts, bodies).catch((error: unknown) =>
          device.log(`drill ${parts.join(":")} failed: ${String(error)}`),
        );
        device.log(`drill ${parts.join(":")} done`);
      }
    });
  }

  /**
   * Runs the steps the app was launched with, once, whichever screen mounts first: the launch
   * argument's on iOS, and the link that opened the app, which no `url` event carries.
   */
  launch(bodies: Bodies): void {
    if (this.#launched) return;
    this.#launched = true;
    const steps = Platform.OS === "ios" ? device.drill() : null;
    if (steps !== null) this.follow(`convex-embedded-demo://drill/${steps}`, bodies);
    void Linking.getInitialURL().then((url) => this.follow(url, bodies));
  }

  async #step([verb, id = "", text = ""]: string[], bodies: Bodies): Promise<void> {
    if (verb === "name") {
      // A sign-in starts once the root has read the session this device holds, and the next
      // step runs once it is signed in (or refused), as the Swift app's waits for its workspace.
      await until(this.account.state, (state) => state.kind !== "unread");
      if (this.account.name !== id) this.account.create(id);
      await until(
        this.account.state,
        (state) =>
          state.kind === "signedIn" ||
          (state.kind === "signedOut" && !state.pending && state.refused !== null),
      );
      return;
    }
    if (verb === "join") {
      const invite = decodeInvite(`convex-embedded-demo://join#${id}`);
      if (invite === undefined) return;
      if (invite.kind === "whole") this.joins.open(invite.text);
      this.navigator.reset([{ kind: "join", invite }]);
      return;
    }
    if (verb === "invite") {
      await until(this.spaces, (spaces) => spaces.some((held) => spaceName(held) === id));
      const audience = this.spaces.get().find((held) => spaceName(held) === id)?.space._id;
      if (audience === undefined) return;
      // The link's origin is no matter: the step passes on only the text after `#`.
      const { token, link } = await this.client.mutation(invite, {
        audience,
        url: "https://localhost/join",
      });
      await this.client.mutation(api.invites.create, { space: audience, token, role: "editor" });
      device.log(`drill invite ${link.slice(link.indexOf("#") + 1)}`);
      return;
    }
    if (verb === "accept") {
      const opened = await this.client.mutation(unlock, { value: id });
      if (opened === null) return device.log("drill accept none");
      // The invite screen's read, held while it joins: the join runs once the device holds it.
      await new Promise<void>((resolve) =>
        this.#hold(api.invites.get, { token: opened.token }, (answer) => {
          if (answer !== null) resolve();
        }),
      );
      const joined = await this.client.mutation(api.spaces.join, { token: opened.token });
      await until(this.spaces, (spaces) => spaces.some((held) => held.space._id === joined));
      device.log("drill accept ok");
      return;
    }
    if (verb === "request") {
      const keys = await this.#answer(state, {}, (keys) =>
        keys.kind === "unlocked" || decodeRequest(keys) !== null ? keys : undefined,
      );
      device.log(`drill request ${decodeRequest(keys) ?? "none"}`);
      return;
    }
    if (verb === "unlock") {
      await this.client.mutation(unlock, { value: id }).then(
        () => device.log("drill unlock ok"),
        (error: unknown) => device.log(`drill unlock ${String(error)}`),
      );
      return;
    }
    if (verb === "unlocked") {
      await this.#answer(state, {}, (keys) => (keys.kind === "unlocked" ? keys : undefined));
      return;
    }
    if (verb === "idle") {
      await this.#connection(
        (state) => state.isWebSocketConnected && state.inflightMutations === 0,
      );
      return;
    }
    if (verb === "online") {
      await this.#connection((state) => state.isWebSocketConnected);
      return;
    }
    if (verb === "offline") {
      await this.#connection((state) => !state.isWebSocketConnected && state.hasEverConnected);
      return;
    }
    if (verb === "linked") {
      await until(this.peers.state, (state) => state.kind === "open" && state.links >= 1);
      // docs/spec/sync/peers.yaml, Keyrings
      await new Promise<void>((resolve) => {
        const seated = (rooms: readonly unknown[] | undefined) => {
          if ((rooms?.length ?? 0) > 0) resolve();
        };
        this.#held.push(this.client.subscribeToPeers(seated));
        seated(this.client.peers());
      });
      return;
    }
    if (verb === "roomed") {
      // docs/spec/sync/peers.yaml, Scope, Homes: a room seats another user.
      await until(this.peers.state, (state) => state.kind === "open");
      await new Promise<void>((resolve) => {
        const seated = (rooms: readonly PeerRoom[] | undefined) => {
          if (rooms?.some((room) => room.members.length > 0) === true) resolve();
        };
        this.#held.push(this.client.subscribeToPeers(seated));
        seated(this.client.peers());
      });
      return;
    }
    if (verb === "made") {
      const [kind, title = ""] = id.split("|");
      // A write before the store has loaded the account's held state is refused, as Swift's waits;
      // a relaunch with the same steps makes no second space of the name, as Swift's skips it.
      if ((await this.#named(title)) !== undefined) return;
      const sealed = kind === "private";
      await this.client.mutation(api.spaces.create, {
        kind: sealed ? "private" : "shared",
        name: title,
      });
      return;
    }
    if (verb === "page") {
      const [name, title = "", text = ""] = id.split("|");
      const held = await this.#named(name);
      if (held === undefined) return;
      const space = held.space._id;
      const page = await this.client.mutation(api.pages.create, {
        space,
        parent: null,
        after: null,
        title,
      });
      await this.client.mutation(api.blocks.insert, {
        space,
        page,
        parent: null,
        after: null,
        key: crypto.randomUUID(),
        type: "paragraph",
        props: {},
        text,
      });
      return;
    }
    if (verb === "image") {
      const [spaceName = "", pageTitle = ""] = id.split("|");
      await this.#image(spaceName, pageTitle);
      return;
    }
    if (verb === "open") {
      const found = await this.#titled(id);
      await this.#open(found.page);
      this.navigator.open(found.space, found.page, wide());
      return;
    }
    if (verb === "exchange") {
      const [mine = "", theirs = "", count = "0", gap = "0"] = id.split("|");
      await this.#exchange(mine, theirs, Number(count), Number(gap));
      return;
    }
    if (verb === "dump") {
      const all = { numItems: 200, cursor: null };
      // The list's own answer, not the sidebar's: a dump launched alone runs before any screen reads.
      const spaces = await this.#answer(
        api.spaces.list,
        { paginationOpts: all },
        (list) => list.page,
      );
      for (const held of spaces) {
        if (held.space.kind === "private") continue;
        const pages = await this.client.query(api.pages.list, {
          space: held.space._id,
          paginationOpts: all,
        });
        const shown: string[] = [];
        for (const page of pages.page) {
          const blocks = await this.client.query(api.pages.blocks, {
            id: page._id,
            paginationOpts: all,
          });
          shown.push(`${readable(page.title)} => ${blocks.page.map(textOf).join(" / ")}`);
        }
        device.log(`dump ${spaceName(held) ?? held.space._id}: ${shown.sort().join(" || ")}`);
      }
      return;
    }
    if (verb === "write") {
      await until(this.spaces, (spaces) => spaces.some((held) => held.space.kind === "shared"));
      const space = this.spaces.get().find((held) => held.space.kind === "shared")?.space._id;
      if (space === undefined) return;
      const page = await this.client.mutation(api.pages.create, {
        space,
        parent: null,
        after: null,
        title: id,
      });
      const key = crypto.randomUUID();
      await this.client.mutation(api.blocks.insert, {
        space,
        page,
        parent: null,
        after: null,
        key,
        type: "paragraph",
        props: {},
        text: "",
      });
      let shown = "";
      for (const letter of Array.from(text)) {
        await this.client.mutation(api.blocks.type, {
          space,
          block: key,
          text: shown + letter,
          base: shown,
        });
        shown += letter;
      }
      return;
    }
    if (verb === "space") {
      const kind = id === "private" ? "private" : "shared";
      await this.client.mutation(api.spaces.create, { kind, name: "" });
      return;
    }
    const named = decodePageId(id);
    if (named === undefined) return;
    const got = await this.#answer(api.pages.get, { id: named }, (answer) => answer ?? undefined);
    await until(this.spaces, (spaces) => spaces.some((held) => held.space._id === got.page.space));
    const space = this.spaces.get().find((held) => held.space._id === got.page.space);
    const page = got.page._id;
    if (space === undefined) return;
    if (verb === "enter") this.navigator.open(space.space._id, page, wide());
    const body = bodies.open(space.space._id, page);
    await until(body.phase, (phase) => phase.kind === "shown");
    if (verb === "burst") {
      const block = last(body);
      if (block !== undefined) await keys(body, () => block, text);
    } else if (verb === "enter") await entered(body.lead, text);
    else if (verb === "merge") await merged(body, Number(text));
  }

  /**
   * Appends `count` letters to the first block of the page titled `mine`, one every `gap` ms, each
   * logged `drill wrote <i>` as it is called, so the latency the bench reads starts there, while the first block of `theirs` is watched and
   * its count of letters logged `drill saw <n>` each time it grows; ends once that count is
   * `count`, after which each change of it is logged `drill shows <n>`. Both pages' reads are the
   * ones `open` held, so they answer from the store while the deployment is cut.
   */
  async #exchange(mine: string, theirs: string, count: number, gap: number): Promise<void> {
    const [own, other] = await Promise.all([this.#titled(mine), this.#titled(theirs)]);
    const block = await this.#first(own.page);
    await this.#first(other.page);
    const args = { id: other.page, paginationOpts: HELD };
    const counted = (blocks: FunctionReturnType<typeof api.pages.blocks> | undefined) =>
      blocks === undefined ? "none" : String((textOf(blocks.page[0]).match(/[a-z]/g) ?? []).length);
    let watched: {
      getCurrentValue: () => FunctionReturnType<typeof api.pages.blocks> | undefined;
    } = { getCurrentValue: () => undefined };
    const seen = new Promise<void>((resolve) => {
      const shown = { letters: -1, done: false };
      watched = this.#hold(api.pages.blocks, args, (blocks) => {
        const letters = (textOf(blocks.page[0]).match(/[a-z]/g) ?? []).length;
        if (shown.done) {
          if (letters !== shown.letters) device.log(`drill shows ${letters}`);
          shown.letters = letters;
          return;
        }
        if (letters <= shown.letters) return;
        shown.letters = letters;
        device.log(`drill saw ${letters}`);
        if (letters < count) return;
        shown.done = true;
        resolve();
      });
    });
    // Where a write stands on this device when it shows late: how far each room member's turns
    // reached the store, beside what the watch above shows (docs/spec/sync/peers.yaml, Observed).
    let reached = "";
    const rooms = this.client.subscribeToPeers((report) => {
      const line = (report ?? [])
        .flatMap((room) => room.members.map((member) => `${member.held}/${member.heard}`))
        .join(" ");
      if (line === reached) return;
      reached = line;
      // docs/spec/queries/watches.yaml, Transition
      device.log(`drill held ${line} watch ${counted(watched.getCurrentValue())}`);
      void this.client.query(api.pages.blocks, args).then(
        (blocks) => device.log(`drill store ${counted(blocks)} at ${line}`),
        () => undefined,
      );
    });
    let text = textOf(block);
    for (let at = 0; at < count; at++) {
      const next = text + LETTERS.charAt(at % LETTERS.length);
      device.log(`drill wrote ${at + 1}`);
      await this.client.mutation(api.blocks.type, {
        space: block.space,
        block: block.key,
        text: next,
        base: text,
      });
      text = next;
      if (at + 1 < count) await new Promise((resolve) => setTimeout(resolve, gap));
    }
    await seen;
    rooms();
  }

  /**
   * Uploads a 1x1 PNG into `pageTitle` in `spaceName` through the app's sealed upload path
   * (`files:generateUploadUrl`, `UploadFetch`, `blocks:image`), then verifies `_storage`
   * holds a sealed envelope (`application/octet-stream`) and `files:resolve` opens the exact PNG
   * bytes back as a local `file:` URL.
   */
  async #image(spaceName: string, pageTitle: string): Promise<void> {
    const held = await this.#named(spaceName);
    if (held === undefined) return device.log(`drill image failed: space ${spaceName} not found`);
    const space = held.space._id;
    const pages = await this.client.query(api.pages.list, {
      space,
      paginationOpts: { numItems: 200, cursor: null },
    });
    const page = pages.page.find((row) => title(row) === pageTitle)?._id;
    if (page === undefined) return device.log(`drill image failed: page ${pageTitle} not found`);
    const token = crypto.randomUUID();
    const url = await this.client.mutation(api.files.generateUploadUrl, {});
    const answer = await this.upload(url, {
      method: "POST",
      headers: { "Content-Type": "image/png" },
      body: PIXEL_PNG,
    });
    const storage = answer.ok ? decodeUploaded(await answer.json()) : undefined;
    if (storage === undefined) {
      return device.log(`drill image failed: upload status ${String(answer.status)}`);
    }
    const blockId = await this.client.mutation(api.blocks.image, {
      space,
      page,
      parent: null,
      after: null,
      key: token,
      token,
      file: storage,
      type: "image",
      props: {
        backgroundColor: "default",
        caption: "",
        height: 1,
        name: "pixel.png",
        previewWidth: 1,
        showPreview: true,
        textAlignment: "left",
        url: `/__convex_embedded/file/${encodeURIComponent(token)}`,
        width: 1,
      },
    });
    const resolved = await this.client.query(api.files.resolve, { token });
    if (typeof resolved !== "string" || !resolved.startsWith("file:")) {
      return device.log(`drill image failed: resolve answered ${String(resolved)}`);
    }
    const listed = await this.client.query(api.files.list, {
      page,
      paginationOpts: { numItems: 200, cursor: null },
    });
    const entry = listed.page.find((item) => item.file.token === token);
    const read = device.bytes(decodeURIComponent(resolved.replace(/^file:(?:\/\/)?/, "")));
    const matched =
      read.byteLength === PIXEL_PNG.byteLength && read.every((byte, at) => byte === PIXEL_PNG[at]);
    device.log(
      `drill image ok block=${blockId} storage=${storage} envelope=${String(entry?.stored?.size ?? -1)} contentType=${entry?.stored?.contentType ?? "none"} url=${resolved} bytes=${String(read.byteLength)} match=${String(matched)}`,
    );
  }

  /** The held space of `name`, as the first page of `spaces:list` carries it: a drill's few spaces. */
  async #named(name: string): Promise<Space | undefined> {
    const held = await this.#answer(
      api.spaces.list,
      { paginationOpts: { numItems: 200, cursor: null } },
      (spaces) => spaces.page,
    );
    return held.find((each) => spaceName(each) === name);
  }

  /** The page titled `name` in one of the shared spaces, once one of them holds it. */
  async #titled(name: string): Promise<{ space: Id<"spaces">; page: Id<"pages"> }> {
    const known = this.#titles.get(name);
    if (known !== undefined) return known;
    await until(this.spaces, (spaces) => spaces.some((held) => held.space.kind === "shared"));
    const shared = this.spaces.get().filter((held) => held.space.kind === "shared");
    const found = await Promise.race(
      shared.map(
        (held) =>
          new Promise<{ space: Id<"spaces">; page: Id<"pages"> }>((resolve) =>
            this.#hold(
              api.pages.list,
              { space: held.space._id, paginationOpts: { numItems: 200, cursor: null } },
              (pages) => {
                const page = pages.page.find((row) => title(row) === name);
                if (page !== undefined) resolve({ space: held.space._id, page: page._id });
              },
            ),
          ),
      ),
    );
    this.#titles.set(name, found);
    return found;
  }

  /**
   * Holds the reads the page's editor holds (`pages:get`, whose `meta` row a write to its blocks
   * reads, its outline and its blocks), once each has answered, so they answer from the store once
   * the deployment is cut (docs/spec/principles.yaml, Deterministic: a watch still loading when it
   * is cut loads until the deployment returns).
   */
  async #open(page: Id<"pages">): Promise<void> {
    const started = Date.now();
    // A promise settles once, so each read's first answer is logged once.
    const answered = (name: string, held: Promise<void>) =>
      held.then(() => device.log(`drill watch ${name} ${String(Date.now() - started)} ms`));
    await Promise.all([
      answered(
        "pages:get",
        new Promise<void>((resolve) => this.#hold(api.pages.get, { id: page }, () => resolve())),
      ),
      answered(
        "pages:outline",
        new Promise<void>((resolve) =>
          this.#hold(api.pages.outline, { id: page }, () => resolve()),
        ),
      ),
      answered(
        "pages:blocks",
        new Promise<void>((resolve) =>
          this.#hold(api.pages.blocks, { id: page, paginationOpts: HELD }, () => resolve()),
        ),
      ),
    ]);
  }

  /** The page's first block, once it holds one, as its held read answers it. */
  #first(page: Id<"pages">) {
    return new Promise<FunctionReturnType<typeof api.pages.blocks>["page"][number]>((resolve) =>
      this.#hold(api.pages.blocks, { id: page, paginationOpts: HELD }, (blocks) => {
        const block = blocks.page[0];
        if (block !== undefined) resolve(block);
      }),
    );
  }

  /** Subscribes `query` for the app's life, `heard` called with each result it lands. */
  #hold<Query extends FunctionReference<"query">>(
    query: Query,
    args: FunctionArgs<Query>,
    heard: (result: FunctionReturnType<Query>) => void,
  ): { getCurrentValue: () => FunctionReturnType<Query> | undefined } {
    const handle = this.client.onUpdate(query, args, heard, (error) =>
      device.log(`drill read failed ${error.message}`),
    );
    this.#held.push(handle);
    return handle;
  }

  /** What `accept` makes of the query's first result it does not answer `undefined` for. */
  #answer<Query extends FunctionReference<"query">, Accepted>(
    query: Query,
    args: FunctionArgs<Query>,
    accept: (result: FunctionReturnType<Query>) => Accepted | undefined,
  ): Promise<Accepted> {
    return new Promise((resolve, reject) => {
      const stop = this.client.onUpdate(
        query,
        args,
        (result) => {
          const accepted = accept(result);
          if (accepted === undefined) return;
          stop();
          resolve(accepted);
        },
        (error) => {
          stop();
          reject(error);
        },
      );
    });
  }

  /** Resolves once the client's connection state is one `done` accepts. */
  #connection(done: (state: ConnectionState) => boolean): Promise<void> {
    if (done(this.client.connectionState())) return Promise.resolve();
    return new Promise((resolve) => {
      const stop = this.client.subscribeToConnectionState((state) => {
        if (!done(state)) return;
        stop();
        resolve();
      });
    });
  }
}

/** The letters `exchange` appends, the `i`th write the `i`th of them, wrapping. */
const LETTERS = "abcdefghijklmnopqrstuvwxyz";

/** A block's text as the drill reads it, locked where this device cannot open it. */
function textOf(row: Parameters<typeof body>[0] | undefined): string {
  return row === undefined ? "" : body(row).content.text;
}
/** A valid 1x1 RGB PNG uploaded by the `image:` drill step. */
const PIXEL_PNG = new Uint8Array([
  137, 80, 78, 71, 13, 10, 26, 10, 0, 0, 0, 13, 73, 72, 68, 82, 0, 0, 0, 1, 0, 0, 0, 1, 8, 2, 0, 0,
  0, 144, 119, 83, 222, 0, 0, 0, 12, 73, 68, 65, 84, 120, 156, 99, 208, 154, 219, 15, 0, 2, 75, 1,
  87, 73, 32, 158, 51, 0, 0, 0, 0, 73, 69, 78, 68, 174, 66, 96, 130,
]);
/** The page size the harness's drills hold each list at, so a later read is the held one. */
const HELD = { numItems: 64, cursor: null };

/** The page's last block of text. */
function last(body: Body): Block | undefined {
  const entries = body.entries.get();
  for (let at = entries.length - 1; at >= 0; at--) {
    const entry = entries[at];
    if (entry?.kind !== "block") continue;
    const block = body.block(entry.id);
    if (block !== undefined && !solid.has(block.row.type)) return block;
  }
  return undefined;
}

/** Types `text` into the block `target` names, one key a frame, as the input hands each over. */
async function keys(body: Body, target: () => Block | undefined, text: string): Promise<void> {
  for (const key of Array.from(text)) {
    const block = target();
    if (block === undefined) return;
    body.changed(block, block.text + key);
    await new Promise<number>((resolve) => requestAnimationFrame(resolve));
  }
}

/** Enter at the end of the title, then `text`, one key a frame, as a keyboard hands each over. */
async function entered(lead: Lead, text: string): Promise<void> {
  for (const key of ["\n", ...Array.from(text)]) {
    const shown = lead.text;
    const at = key === "\n" ? lead.lines.get().title.length : shown.length;
    lead.select(at, at);
    if (key === "\n") lead.enter();
    else lead.change(shown.slice(0, at) + key + shown.slice(at));
    await new Promise<number>((resolve) => requestAnimationFrame(resolve));
  }
}

/**
 * Enter at the offset `at` of the head's line under the title, then Backspace at the start of the
 * block it split off, which joins it back onto the head's line, through the calls the keys make.
 */
async function merged(body: Body, at: number): Promise<void> {
  const { lead } = body;
  const caret = lead.lines.get().title.length + 1 + at;
  lead.select(caret, caret);
  lead.enter();
  await until(body.focused, (id) => id !== null && !lead.holds(id));
  const block = body.focusedBlock();
  if (block !== undefined) body.backspace(block);
}

/** Resolves once `signal` holds a value `done` accepts. */
/** Whether the window is wide now, as the shell's `useWide` reads it, so a page opens beside the sidebar. */
function wide(): boolean {
  return Dimensions.get("window").width >= wideWidth;
}

function until<T>(signal: Signal<T>, done: (value: T) => boolean): Promise<void> {
  if (done(signal.get())) return Promise.resolve();
  return new Promise((resolve) => {
    const stop = signal.subscribe(() => {
      if (!done(signal.get())) return;
      stop();
      resolve();
    });
  });
}
