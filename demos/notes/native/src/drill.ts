import { api } from "$convex/_generated/api";
import type { ConvexEmbeddedClient } from "@estifanos-sh/convex-embedded/native";
import { Platform } from "react-native";

import type { Account } from "./account";
import type { Bodies } from "./bodies";
import type { Block, Body } from "./body";
import type { Lead } from "./lead";
import { device } from "./device";
import type { Joins } from "./joins";
import type { Navigator } from "./navigator";

import { solid } from "../../lib/kinds";
import { Signal } from "../../lib/signal";
import type { Space } from "../../lib/workspace";

/**
 * What a `convex-embedded-demo://drill/<steps>` link asks the app to do by itself, through the
 * owners a person's keys drive, so a simulator or emulator run with no hand on it shows the
 * editor's writes, as the Swift and Android apps' drills do (`demos/notes/swift/Notes/Drill.swift`):
 * `name:<name>` signs in; `space:<kind>` makes a `shared` or `private` space, its home page blank;
 * `join:<text>` opens an invite link's text, as its link would;
 * `burst:<page>:<text>` types `text` at the end of the page's last block of
 * text, a key a frame, waiting for no write; `open:<page>` opens the page; `enter:<page>:<text>`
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

  constructor(
    private readonly client: ConvexEmbeddedClient,
    private readonly account: Account,
    private readonly navigator: Navigator,
    private readonly joins: Joins,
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
    const steps = Platform.OS === "ios" ? device.drill() : null;
    if (steps !== null) this.follow(`convex-embedded-demo://drill/${steps}`, bodies);
  }

  async #step([verb, id = "", text = ""]: string[], bodies: Bodies): Promise<void> {
    if (verb === "name") {
      if (this.account.state.get().name !== id) this.account.signIn(id);
      return;
    }
    if (verb === "join") {
      if (id !== "") this.joins.open(id);
      this.navigator.reset([{ kind: "join", text: id }]);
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
    if (verb === "enter" || verb === "open") this.navigator.open(space.space._id, page, false);
    if (verb === "open") return;
    const body = bodies.open(space.space._id, page, space.space.kind === "private");
    await until(body.loaded, (loaded) => loaded);
    if (verb === "burst") {
      const block = last(body);
      if (block !== undefined) await keys(body, () => block, text);
    } else if (verb === "enter") await entered(body.lead, text);
    else if (verb === "merge") await merged(body, Number(text));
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

/** Enter at the end of the title, then `text`, one key a frame, as a keyboard hands each over. */
async function entered(lead: Lead, text: string): Promise<void> {
  for (const key of ["\n", ...Array.from(text)]) {
    const shown = lead.text;
    const at = key === "\n" ? lead.lines.get().title.length : shown.length;
    lead.select(at);
    lead.change(shown.slice(0, at) + key + shown.slice(at));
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
  const shown = lead.text;
  lead.select(caret);
  lead.change(`${shown.slice(0, caret)}\n${shown.slice(caret)}`);
  await until(body.focused, (id) => id !== null && !lead.holds(id));
  const block = body.focusedBlock();
  if (block !== undefined) body.backspace(block);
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
