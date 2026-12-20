// node --import ./packages/embedded/bench/p2p/hook.ts packages/embedded/bench/p2p/device.ts \
//   <application> <store> <url> <name> <passkey> <origin> <steps>
//
// The notes demo on Node, driven as `demos/notes/swift/Notes/Drill.swift` drives the iOS app: each
// step of `<steps>` (joined by `,`) runs in order and prints `<ms> drill <step> done`, with the
// same lines the app logs between (`drill request`, `drill unlock`, `drill wrote`, `drill saw`,
// `dump`), so `bench/p2p.ts` reads every host alike. It signs in as `<name>` with the run user's
// software passkey in the file `<passkey>` (`passkey.ts`), as a ceremony from `<origin>`. The process stays open after the last step,
// its session linked, until the harness ends it.
import { createInterface } from "node:readline";

import { ConvexEmbeddedClient } from "@estifanos-sh/convex-embedded/node";
import { Session } from "@estifanos-sh/convex-embedded/peer";
import { makeFunctionReference } from "convex/server";
import type { Value } from "convex/values";

import { record, text } from "../../src/lib/record.ts";
import { Passkey, type Tokens } from "./passkey.ts";

const LETTERS = "abcdefghijklmnopqrstuvwxyz";
const ALL = { numItems: 200, cursor: null };
/** A page's blocks as the editor holds them (`demos/notes/swift/Notes/Blocks.swift`, `Body`). */
const HELD = { numItems: 64, cursor: null };
/** The icon `write:patch` sets. */
const ICON = "pin";
/** The one space every host's pages are in, as `bench/p2p.ts` names it. */
const SPACE = "P2P";

type Args = Record<string, Value>;

/** The first page of `pages:list` a device reads, which holds every page a run makes. */
const LISTED = { numItems: 200, cursor: null };
class Device {
  private readonly client: ConvexEmbeddedClient;
  private session: Session;

  constructor(client: ConvexEmbeddedClient, session: Session) {
    this.client = client;
    this.session = session;
    session.subscribeToState((state) => this.print(`session ${JSON.stringify(state)}`));
    // The core's whole peers report, as the devtools panel reads it, each time it moves.
    const shown = (value: unknown): unknown =>
      value instanceof Uint8Array
        ? Buffer.from(value).toString("hex").slice(0, 8)
        : typeof value === "bigint"
          ? Number(value)
          : Array.isArray(value)
            ? value.map(shown)
            : typeof value === "object" && value !== null
              ? Object.fromEntries(Object.entries(value).map(([k, v]) => [k, shown(v)]))
              : value;
    let last = "";
    const handle = Reflect.get(client, Symbol.for("convex-embedded.handle"));
    let keyed = "";
    handle?.keys?.subscribe((report: unknown) => {
      const line = JSON.stringify(shown(report));
      if (line === keyed) return;
      keyed = line;
      this.print(`keys ${line}`);
    });
    handle?.peers?.subscribe((report: unknown) => {
      const { counts: _counts, ...rest } = record(report) ?? {};
      const line = JSON.stringify(shown(rest));
      if (line === last) return;
      last = line;
      this.print(`peers ${line}`);
    });
  }

  static async open(
    application: string,
    path: string,
    url: string,
    name: string,
    passkey: Passkey,
  ): Promise<Device> {
    const client = new ConvexEmbeddedClient(url, { application, path });
    let tokens: Tokens = await passkey.signIn(url, name);
    // A forced fetch rotates the session; a deployment out of reach keeps the token held, whose
    // writes wait for a later refresh (docs/spec/sync/remote.yaml).
    client.setAuth(async ({ forceRefreshToken }) => {
      if (!forceRefreshToken) return tokens.access;
      const fresh = await Passkey.refreshed(url, tokens.refresh).catch(() => tokens);
      if (fresh === undefined) return null;
      tokens = fresh;
      return tokens.access;
    });
    await client.open();
    return new Device(client, await Session.open(client));
  }

  print(line: string): void {
    process.stdout.write(`${Date.now()} drill ${line}\n`);
  }

  mutation(name: string, args: Args): Promise<unknown> {
    return this.client.mutation(makeFunctionReference<"mutation">(name), args);
  }

  /** The rows of each answer the `unstood` step's page was handed offline. */
  private readonly unstood: number[] = [];

  /** The watches held for as long as the device runs, by query and arguments. */
  private readonly held = new Set<string>();

  /**
   * The query held from now on, as the app's screens hold the lists they show: a watch opened
   * while the deployment is cut loads until it returns, and one held answers from the store.
   */
  hold(name: string, args: Args): void {
    const key = `${name} ${JSON.stringify(args)}`;
    if (this.held.has(key)) return;
    this.held.add(key);
    this.client.onUpdate(makeFunctionReference<"query">(name), args, () => undefined);
  }

  /** The query's first answer `found` reads a value from, each later answer read until one does. */
  until<T>(name: string, args: Args, found: (answer: unknown) => T | undefined): Promise<T> {
    // Each wait and each answer it is handed, with whether the socket was up when it came, so a
    // run that stalls names the read it waited on (docs/spec/queries/watches.yaml, Holds), and an
    // answer that reads no value as its row count and text, so an empty page shows as one.
    const key = `${name} ${JSON.stringify(args)}`;
    const socket = () =>
      this.client.connectionState().isWebSocketConnected ? "online" : "offline";
    this.print(`until ${key} waits ${socket()}`);
    return new Promise((resolve, reject) => {
      const stop = this.client.onUpdate(
        makeFunctionReference<"query">(name),
        args,
        (answer: unknown) => {
          const value = found(answer);
          const shape =
            value === undefined
              ? ` ${Device.rows(answer).length} ${JSON.stringify(answer ?? null).slice(0, 400)}`
              : "";
          this.print(`until ${key} ${value === undefined ? "not" : "found"} ${socket()}${shape}`);
          if (value === undefined) return;
          queueMicrotask(() => stop());
          resolve(value);
        },
        (error: Error) => {
          this.print(`until ${key} error ${socket()} ${error.message}`);
          reject(error);
        },
      );
    });
  }

  answer(name: string, args: Args): Promise<unknown> {
    return this.until(name, args, (answer) => ({ answer })).then(({ answer }) => answer);
  }

  /** The shared and private spaces `answer`'s page lists, each named by its `names` row. */
  static listed(answer: unknown): Array<{ id: string; name: string; kind: string }> {
    const page = record(answer)?.page;
    return (Array.isArray(page) ? page : []).flatMap((row: unknown) => {
      const space = record(record(row)?.space);
      const id = text(space?._id);
      const kind = text(space?.kind);
      const name = text(record(record(row)?.name)?.name) ?? "";
      return id === undefined || kind === undefined ? [] : [{ id, name, kind }];
    });
  }

  async spaces(): Promise<Array<{ id: string; name: string; kind: string }>> {
    return Device.listed(await this.answer("spaces:list", { paginationOpts: LISTED }));
  }

  /** The space named `name`, once an answer of `spaces:list` lists it. */
  space(name: string): Promise<{ id: string; name: string; kind: string }> {
    this.hold("spaces:list", { paginationOpts: LISTED });
    return this.until("spaces:list", { paginationOpts: LISTED }, (answer) => {
      const listed = Device.listed(answer);
      this.print(`spaces ${JSON.stringify(listed.map((one) => `${one.kind}:${one.name}`))}`);
      return listed.find((one) => one.name === name);
    });
  }

  async pages(space: string): Promise<Array<{ id: string; title: string }>> {
    const listed = record(await this.answer("pages:list", { space, paginationOpts: LISTED }))?.page;
    return (Array.isArray(listed) ? listed : []).flatMap((row: unknown) => {
      const id = text(record(row)?._id);
      const title = text(record(row)?.title);
      return id === undefined || title === undefined ? [] : [{ id, title }];
    });
  }

  /** The page titled `title` in a shared space, once an answer of its list names it. */
  async find(title: string): Promise<{ space: string; page: string }> {
    const space = await this.space(SPACE);
    const args = { space: space.id, paginationOpts: LISTED };
    this.hold("pages:list", args);
    const page = await this.until("pages:list", args, (answer) => {
      const rows = record(answer)?.page;
      const row = (Array.isArray(rows) ? rows : []).find(
        (one: unknown) => text(record(one)?.title) === title,
      );
      return text(record(row)?._id);
    });
    return { space: space.id, page };
  }

  /** Each row of a `pages:blocks` answer as its id and `_creationTime`, which a run judges (`bench/p2p.ts`, `doubled`). */
  static rows(this: void, answer: unknown): Array<{ id: string; creationTime: number }> {
    const rows = record(answer)?.page;
    return (Array.isArray(rows) ? rows : []).map((row: unknown) => ({
      id: text(record(row)?._id) ?? "",
      creationTime: Number(record(row)?._creationTime),
    }));
  }

  /** The first block of `page`: its id and text, as the iOS app's `exchange` reads it. */
  static first(this: void, answer: unknown): { key: string; text: string } | undefined {
    const rows = record(answer)?.page;
    const row = record(Array.isArray(rows) ? rows[0] : undefined);
    const key = text(row?.key);
    const content = text(record(row?.content)?.text);
    return key === undefined || content === undefined ? undefined : { key, text: content };
  }

  async step(step: string): Promise<void> {
    const [verb = "", rest = ""] = step.split(/:(.*)/s);
    const parts = rest.split("|");
    switch (verb) {
      case "made": {
        const [kind = "shared", name = ""] = parts;
        if (!(await this.spaces()).some((space) => space.name === name))
          await this.mutation("spaces:create", { kind, name });
        break;
      }
      case "page": {
        const [spaceName = "", title = "", body = ""] = parts;
        const space = await this.space(spaceName);
        const page = await this.mutation("pages:create", {
          space: space.id,
          parent: null,
          after: null,
          title,
        });
        await this.mutation("blocks:insert", {
          space: space.id,
          page: text(page) ?? "",
          parent: null,
          after: null,
          key: crypto.randomUUID(),
          type: "paragraph",
          props: {},
          text: body,
        });
        break;
      }
      case "request": {
        // The space's rows held before the keys unlock, as an app's space list holds them
        // (docs/spec/sync/peers.yaml, Keyrings).
        this.hold("spaces:list", { paginationOpts: LISTED });
        await this.until("spaces:list", { paginationOpts: LISTED }, (answer) =>
          Device.listed(answer).length > 0 ? true : undefined,
        );
        const request = await this.until("_embedded/keys:state", {}, (answer) => {
          const keys = record(answer);
          if (keys?.kind === "unlocked") return "none";
          return text(keys?.request);
        });
        this.print(`request ${request}`);
        break;
      }
      case "unlocked":
        await this.until("_embedded/keys:state", {}, (answer) =>
          record(answer)?.kind === "unlocked" ? true : undefined,
        );
        break;
      case "unlock": {
        try {
          await this.mutation("_embedded/keys:unlock", { value: rest });
          this.print("unlock ok");
        } catch (error) {
          this.print(`unlock ${error instanceof Error ? error.message : String(error)}`);
        }
        break;
      }
      // docs/spec/sync/peers.yaml, Connection: this end's session closed, every link it held ended.
      case "part":
        await this.session.close();
        break;
      // docs/spec/sync/peers.yaml, Connection: a session again, dialing anew.
      case "share":
        this.session = await Session.open(this.client);
        this.session.subscribeToState((state) => this.print(`session ${JSON.stringify(state)}`));
        break;
      // docs/spec/sync/peers.yaml, Connection: no link held, the far end's close heard.
      case "parted":
        await new Promise<void>((resolve) => {
          const parted = () => {
            const state = this.session.state();
            return state.kind !== "open" || state.links === 0;
          };
          if (parted()) return resolve();
          const stop = this.session.subscribeToState(() => {
            if (!parted()) return;
            stop();
            resolve();
          });
        });
        break;
      case "reshare":
        await this.session.close();
        this.session = await Session.open(this.client);
        this.session.subscribeToState((state) => this.print(`session ${JSON.stringify(state)}`));
        break;
      // docs/spec/sync/peers.yaml, Gated: the session `reshare` opened holds a link again.
      case "relinked":
      case "linked":
        await new Promise<void>((resolve) => {
          const linked = () => {
            const state = this.session.state();
            return state.kind === "open" && state.links > 0;
          };
          if (linked()) return resolve();
          const stop = this.session.subscribeToState(() => {
            if (!linked()) return;
            stop();
            resolve();
          });
        });
        // docs/spec/sync/peers.yaml, Keyrings
        await new Promise<void>((resolve) => {
          if ((this.client.peers()?.length ?? 0) > 0) return resolve();
          const stop = this.client.subscribeToPeers((rooms) => {
            if ((rooms?.length ?? 0) === 0) return;
            stop();
            resolve();
          });
        });
        break;
      // docs/spec/sync/pages.yaml, Stand: the page held to the deployment's end with its stand
      // taken off, its sealed cursor alone, answered online; each answer kept with the socket's state.
      case "unstood": {
        const found = await this.find(rest);
        const cut = await this.until(
          "pages:blocks",
          { id: found.page, paginationOpts: { numItems: 1, cursor: null } },
          // The deployment's end, sealed (`"e"`), never the store's own before its copy lands.
          (answer) => {
            const next = record(answer);
            if (next?.isDone !== false) return undefined;
            const body = record(
              JSON.parse(Buffer.from(text(next.continueCursor) ?? "", "base64url").toString()),
            );
            return typeof body?.e === "string" ? body : undefined;
          },
        );
        const { k: _stand, ...sealed } = cut;
        const endCursor = Buffer.from(JSON.stringify(sealed)).toString("base64url");
        const args = { id: found.page, paginationOpts: { numItems: 1, cursor: null, endCursor } };
        this.client.onUpdate(makeFunctionReference<"query">("pages:blocks"), args, (answer) => {
          if (this.client.connectionState().isWebSocketConnected) return;
          this.unstood.push(Device.rows(answer).length);
        });
        await this.until("pages:blocks", args, Device.first);
        break;
      }
      // The held page's answers while offline, the far end's frames running it again: how many,
      // and the fewest rows one held (docs/spec/queries/watches.yaml, Holds).
      case "unstood-check":
        this.print(`unstood ${this.unstood.length} ${Math.min(...this.unstood)}`);
        break;
      // docs/spec/sync/peers.yaml, Placed: the far end's frames held, at least `rest` turns of one
      // route.
      // `caught`: some route holds every turn its author's `hello` named.
      case "heard":
      case "caught": {
        const want = Number(rest || "1");
        const handle = Reflect.get(this.client, Symbol.for("convex-embedded.handle"));
        await new Promise<void>((resolve) => {
          let done = false;
          const stop = handle?.peers?.subscribe((report: unknown) => {
            const routes = record(report)?.routes;
            const held =
              Array.isArray(routes) &&
              routes.some((route) => {
                const turns = Number(record(route)?.held);
                return verb === "caught"
                  ? turns >= 1 && turns >= Number(record(route)?.heard)
                  : turns >= want;
              });
            if (!held || done) return;
            done = true;
            queueMicrotask(() => stop?.());
            resolve();
          });
        });
        break;
      }
      // docs/spec/storage/ids.md, First; docs/spec/sync/pages.yaml, Echo: the page titled `rest`
      // under the id that reached this device first, and its first block read through that id.
      case "titled": {
        const found = await this.find(rest);
        this.print(`titled ${found.page}`);
        this.hold("pages:blocks", { id: found.page, paginationOpts: HELD });
        await this.until("pages:blocks", { id: found.page, paginationOpts: HELD }, (answer) => {
          this.print(`rows ${JSON.stringify(Device.rows(answer))}`);
          return Device.first(answer);
        });
        break;
      }
      // docs/spec/sync/peers.yaml, Scope, Homes: two users' devices link through the room they
      // share, which a session's links never count.
      case "roomed":
        await new Promise<void>((resolve) => {
          const roomed = () =>
            this.session.state().kind === "open" &&
            (this.client.peers() ?? []).some((room) => room.members.length > 0);
          if (roomed()) return resolve();
          const stops: Array<() => void> = [];
          const check = () => {
            if (!roomed()) return;
            for (const stop of stops) stop();
            resolve();
          };
          stops.push(this.session.subscribeToState(check), this.client.subscribeToPeers(check));
        });
        break;
      case "offline":
      case "online":
      case "idle":
        await new Promise<void>((resolve) => {
          const reached = () => {
            const state = this.client.connectionState();
            if (verb === "offline") return !state.isWebSocketConnected;
            return (
              state.isWebSocketConnected && (verb === "online" || state.inflightMutations === 0)
            );
          };
          if (reached()) return resolve();
          const stop = this.client.subscribeToConnectionState(() => {
            if (!reached()) return;
            stop();
            resolve();
          });
        });
        break;
      // `ask` holds the page's reads and goes on before they answer; `asked` waits for that answer.
      case "open":
      case "ask": {
        const found = await this.find(rest);
        this.hold("pages:blocks", { id: found.page, paginationOpts: HELD });
        this.hold("pages:outline", { id: found.page });
        // The page's `meta` row, which `blocks:type` reads, reaches the device only through it.
        this.hold("pages:get", { id: found.page });
        if (verb === "open")
          await this.until("pages:blocks", { id: found.page, paginationOpts: HELD }, Device.first);
        break;
      }
      case "asked": {
        const found = await this.find(rest);
        await this.until("pages:blocks", { id: found.page, paginationOpts: HELD }, Device.first);
        break;
      }
      // docs/spec/sync/keys.yaml, Invited: the space's invite and its application row, as the
      // Swift drill's `invite` mints them; logs the text after the link's `#`.
      case "invite": {
        const space = await this.space(rest);
        const minted = record(
          await this.mutation("_embedded/keys:invite", {
            audience: space.id,
            url: "https://localhost/join",
          }),
        );
        const token = text(minted?.token) ?? "";
        await this.mutation("invites:create", { space: space.id, token, role: "editor" });
        this.print(`invite ${(text(minted?.link) ?? "").split("#").pop() ?? ""}`);
        break;
      }
      // The invite screen's Join: the text unlocked, the invite's row held until it answers,
      // then the application's join, and the space listed.
      case "accept": {
        try {
          const unlocked = record(await this.mutation("_embedded/keys:unlock", { value: rest }));
          const token = text(unlocked?.token);
          if (token === undefined) {
            this.print("accept none");
            break;
          }
          this.hold("invites:get", { token });
          await this.until("invites:get", { token }, (answer) =>
            answer === null ? undefined : true,
          );
          const joined = text(await this.mutation("spaces:join", { token }));
          await this.until("spaces:list", { paginationOpts: LISTED }, (answer) =>
            Device.listed(answer).some((one) => one.id === joined) ? true : undefined,
          );
          this.print("accept ok");
        } catch (error) {
          this.print(`accept ${error instanceof Error ? error.message : String(error)}`);
        }
        break;
      }
      // docs/spec/sync/peers.yaml, Placed: the first block of the page titled `rest` typed to the
      // text it holds, one frame patching a row the far end holds under its hosted id.
      case "retype": {
        const found = await this.find(rest);
        const block = await this.until(
          "pages:blocks",
          { id: found.page, paginationOpts: HELD },
          Device.first,
        );
        await this.mutation("blocks:type", {
          space: found.space,
          block: block.key,
          text: block.text,
          base: block.text,
        });
        break;
      }
      // The harness's word `rest`, a line `!rest` on stdin, which no step queue holds back.
      case "told":
        await told(rest);
        break;
      // docs/spec/sync/peers.yaml, Placed: on the page titled by the second part, an `insert` of a
      // block after its first, a `patch` of the page row, or `both`.
      case "write": {
        const [kind = "", title = ""] = parts;
        const found = await this.find(title);
        if (kind !== "patch") {
          const first = await this.until(
            "pages:blocks",
            { id: found.page, paginationOpts: HELD },
            Device.first,
          );
          await this.mutation("blocks:insert", {
            space: found.space,
            page: found.page,
            parent: null,
            after: first.key,
            key: crypto.randomUUID(),
            type: "paragraph",
            props: {},
            text: "landed",
          });
        }
        if (kind !== "insert") await this.mutation("pages:update", { id: found.page, icon: ICON });
        break;
      }
      // docs/spec/sync/peers.yaml, Placed: the page titled by the first part once its held reads
      // show at least the second part's blocks and, where the third is not `-`, that icon.
      case "shows": {
        const [title = "", rows = "1", icon = "-"] = parts;
        const found = await this.find(title);
        await this.until("pages:blocks", { id: found.page, paginationOpts: HELD }, (answer) =>
          Device.rows(answer).length >= Number(rows) ? true : undefined,
        );
        if (icon !== "-")
          await this.until("pages:get", { id: found.page }, (answer) =>
            text(record(record(answer)?.page)?.icon) === icon ? true : undefined,
          );
        break;
      }
      case "exchange":
        await this.exchange(parts);
        break;
      case "split": {
        const found = await this.find(parts[0] ?? "");
        const block = await this.until(
          "pages:blocks",
          { id: found.page, paginationOpts: HELD },
          Device.first,
        );
        const made = await this.mutation("blocks:split", {
          space: found.space,
          block: block.key,
          at: block.text.length,
          key: crypto.randomUUID(),
          type: "paragraph",
          props: {},
          base: block.text,
        });
        this.print(`split ${text(made) ?? ""}`);
        break;
      }
      case "dump":
        await this.dump();
        break;
      // docs/spec/principles.yaml, Deterministic: the space's members as this device's held list
      // answers them, once it shows `name` as `role` (any answer without one), each as name:role.
      case "roles": {
        const [spaceName = "", who = "", role = ""] = parts;
        const space = await this.space(spaceName);
        this.hold("members:list", { space: space.id, paginationOpts: LISTED });
        const shown = await this.until(
          "members:list",
          { space: space.id, paginationOpts: LISTED },
          (answer) => {
            const page = record(answer)?.page;
            const rows = (Array.isArray(page) ? page : []).map(record);
            if (
              who !== "" &&
              !rows.some((row) => text(row?.name) === who && text(row?.role) === role)
            )
              return undefined;
            return rows.map((row) => `${text(row?.name) ?? ""}:${text(row?.role) ?? ""}`).sort();
          },
        );
        this.print(`roles ${JSON.stringify(shown)}`);
        break;
      }
      // The Members sheet's role menu: the member named `name` (`self` for this device's) set to `role`.
      case "role": {
        const [spaceName = "", who = "", role = ""] = parts;
        const space = await this.space(spaceName);
        const rows = await this.answer("members:list", { space: space.id, paginationOpts: LISTED });
        const page = record(rows)?.page;
        const row = (Array.isArray(page) ? page : [])
          .map(record)
          .find((one) => text(one?.name) === (who === "self" ? name : who));
        try {
          await this.mutation("members:update", { id: text(row?._id) ?? "", role });
          this.print(`role ok`);
        } catch (error) {
          this.print(`role ${error instanceof Error ? error.message : String(error)}`);
        }
        break;
      }
      default:
        this.print(`unknown ${step}`);
    }
    this.print(`${step} done`);
  }

  async exchange([mine = "", theirs = "", count = "0", gap = "0"]: string[]): Promise<void> {
    const n = Number(count);
    const [own, other] = [await this.find(mine), await this.find(theirs)];
    let block = await this.until(
      "pages:blocks",
      { id: own.page, paginationOpts: HELD },
      Device.first,
    );
    let seen = 0;
    const watched = this.until(
      "pages:blocks",
      { id: other.page, paginationOpts: HELD },
      (answer) => {
        this.print(`rows ${JSON.stringify(Device.rows(answer))}`);
        const content = Device.first(answer)?.text ?? "";
        const letters = content.replace(/[^a-z]/g, "").length;
        const expected = `-${LETTERS.repeat(Math.ceil(letters / LETTERS.length)).slice(0, letters)}`;
        if (content !== expected) return undefined;
        if (letters > seen) {
          seen = letters;
          this.print(`saw ${seen}`);
        }
        return letters === n ? true : undefined;
      },
    );
    for (let at = 0; at < n; at++) {
      const next: string = block.text + LETTERS[at % LETTERS.length];
      this.print(`wrote ${at + 1}`);
      try {
        await this.mutation("blocks:type", {
          space: own.space,
          block: block.key,
          text: next,
          base: block.text,
        });
        block = { key: block.key, text: next };
      } catch (error) {
        this.print(`write failed ${error instanceof Error ? error.message : String(error)}`);
      }
      await new Promise((resolve) => setTimeout(resolve, Number(gap)));
    }
    await watched;
    // From here on, each change of what the held page shows, its text with it, so a run judges each
    // render against the versions the deployment can hold (`bench/p2p.ts`, `judged`).
    let shows = `-${LETTERS.repeat(Math.ceil(n / LETTERS.length)).slice(0, n)}`;
    this.client.onUpdate(
      makeFunctionReference<"query">("pages:blocks"),
      { id: other.page, paginationOpts: HELD },
      (answer: unknown) => {
        this.print(`rows ${JSON.stringify(Device.rows(answer))}`);
        const text = Device.first(answer)?.text ?? "";
        if (text === shows) return;
        shows = text;
        this.print(`shows ${text.replace(/[^a-z]/g, "").length} ${text}`);
      },
    );
  }

  async dump(): Promise<void> {
    for (const space of await this.spaces()) {
      if (space.kind !== "shared") continue;
      const shown: string[] = [];
      for (const page of await this.pages(space.id)) {
        const rows = record(
          await this.answer("pages:blocks", { id: page.id, paginationOpts: ALL }),
        )?.page;
        const texts = Array.isArray(rows)
          ? rows.map((row: unknown) => text(record(record(row)?.content)?.text))
          : [];
        shown.push(`${page.title} => ${texts.join(" / ")}`);
      }
      process.stdout.write(`${Date.now()} dump ${space.name}: ${shown.sort().join(" || ")}\n`);
    }
  }
}

const [application, store, url, name, passkey, origin, steps] = process.argv.slice(2);
if (
  application === undefined ||
  store === undefined ||
  url === undefined ||
  name === undefined ||
  passkey === undefined ||
  origin === undefined
)
  throw new Error("usage: device.ts <application> <store> <url> <name> <passkey> <origin> <steps>");
const heard = new Map<string, PromiseWithResolvers<void>>();
const words = (word: string): PromiseWithResolvers<void> => {
  const held = heard.get(word) ?? Promise.withResolvers<void>();
  heard.set(word, held);
  return held;
};
const told = (word: string): Promise<void> => words(word).promise;
const device = await Device.open(application, store, url, name, new Passkey(passkey, origin));
const run = async (line: string): Promise<void> => {
  for (const step of line.split(",").filter((one) => one !== "")) await device.step(step);
};
// Later steps arrive a line each on stdin, run in order, as a relaunch hands the iOS app its next;
// a line `!word` is the harness's word, which a `told:word` step waits on.
let queue = run(steps ?? "");
createInterface({ input: process.stdin }).on("line", (line) => {
  if (line.startsWith("!")) return words(line.slice(1)).resolve();
  queue = queue.then(() => run(line));
});
