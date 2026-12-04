import { api } from "$convex/_generated/api";
import type { ConvexEmbeddedClient } from "@estifanos-sh/convex-embedded/native";
import { Platform, Settings } from "react-native";

import type { Account } from "./account";
import type { Bodies } from "./bodies";
import type { Block, Body } from "./body";
import type { Navigator } from "./navigator";

import { solid } from "../../lib/kinds";
import { Signal } from "../../lib/signal";
import type { Space } from "../../lib/workspace";

/**
 * What a `convex-embedded-demo://drill/<steps>` link asks the app to do by itself, through the
 * owners a person's keys drive, so a simulator or emulator run with no hand on it shows the
 * editor's writes, as the Swift and Android apps' drills do (`demos/notes/swift/Notes/Drill.swift`):
 * `name:<name>` signs in; `space:<kind>` makes a `shared` or `private` space, its home page blank;
 * `burst:<page>:<text>` types `text` at the end of the page's last block of
 * text, a key a frame, waiting for no write; `enter:<page>:<text>` opens the page, presses Enter
 * in its title and types `text` into the block that takes the caret; `title:<page>:<text>` does the
 * same from the first frame, each key into the input with the caret, the title until that block
 * takes it. Steps are joined by `,`, the
 * text percent-encoded; a page step waits for the workspace to hold the page. An iOS simulator, which
 * opens no link without a tap, passes the steps as the launch argument `-drill <steps>`, encoded
 * once more: the argument is read as a property list, which takes a `:` for a path.
 */
export class Drill {
  /** The spaces the workspace holds, as its sidebar last read them; empty while signed out. */
  readonly spaces = new Signal<readonly Space[]>([]);
  #last: Promise<void> = Promise.resolve();
  #launched = false;

  constructor(
    private readonly client: ConvexEmbeddedClient,
    private readonly account: Account,
    private readonly navigator: Navigator,
  ) {}

  /** Runs the link's steps after those of every link before it; a link that is no drill is ignored. */
  follow(url: string | null, bodies: Bodies): void {
    const steps = /^[a-z-]+:\/\/drill\/(.+)$/.exec(url ?? "")?.[1];
    if (steps === undefined) return;
    this.#last = this.#last.then(async () => {
      for (const step of steps.split(","))
        await this.#step(step.split(":").map(decodeURIComponent), bodies);
    });
  }

  /** Runs the launch argument's steps, once. */
  launch(bodies: Bodies): void {
    if (this.#launched) return;
    this.#launched = true;
    const steps: unknown = Platform.OS === "ios" ? Settings.get("drill") : undefined;
    if (typeof steps === "string")
      this.follow(`convex-embedded-demo://drill/${decodeURIComponent(steps)}`, bodies);
  }

  async #step([verb, id = "", text = ""]: string[], bodies: Bodies): Promise<void> {
    if (verb === "name") {
      if (this.account.state.get().name !== id) this.account.signIn(id);
      return;
    }
    if (verb === "space") {
      const kind = id === "private" ? "private" : "shared";
      await this.client.mutation(api.spaces.create, { kind, title: "" });
      return;
    }
    const holds = (held: Space) =>
      held.space.home === id || held.space.pages.some((node) => node.page === id);
    await until(this.spaces, (spaces) => spaces.some(holds));
    const space = this.spaces.get().find(holds);
    const page =
      space?.space.home === id
        ? space.space.home
        : space?.space.pages.find((node) => node.page === id)?.page;
    if (space === undefined || page === undefined) return;
    if (verb === "enter" || verb === "title") this.navigator.open(space.space._id, page, false);
    const body = bodies.open(space.space._id, page, space.space.kind === "private");
    await until(body.loaded, (loaded) => loaded);
    if (verb === "burst") {
      const block = last(body);
      if (block !== undefined) await keys(body, () => block, text);
    } else if (verb === "enter") {
      body.start();
      await until(body.focused, (focused) => focused !== null);
      await keys(body, () => body.focusedBlock(), text);
    } else if (verb === "title") {
      body.start();
      await entered(body, text);
    }
  }
}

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
    body.typed(block, block.text + key);
    await new Promise<number>((resolve) => requestAnimationFrame(resolve));
  }
}

/**
 * Types `text` right after Enter in a blank title, one key a frame, as a keyboard hands each to the
 * input with the caret: the title until a block takes it, then that block.
 */
async function entered(body: Body, text: string): Promise<void> {
  let title = "";
  for (const key of Array.from(text)) {
    const block = body.focusedBlock();
    if (block !== undefined) body.typed(block, block.text + key);
    else if (body.hold("", title + key)) title += key;
    await new Promise<number>((resolve) => requestAnimationFrame(resolve));
  }
}

/** Resolves once `signal` holds a value `done` accepts. */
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
