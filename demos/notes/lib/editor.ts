import type { ConvexReactClient } from "convex/react";
import type { PaginationOptions } from "convex/server";
import type { Infer } from "convex/values";

import { api } from "../convex/_generated/api.ts";
import type { Id } from "../convex/_generated/dataModel.ts";
import type { tableRows } from "../convex/schema.ts";
import type { Blocks } from "./blocks.ts";
import type { Failure, Failures } from "./failure.ts";
import {
  continued,
  lists,
  matching,
  numbered,
  paragraph,
  shortcuts,
  slashed,
  solid,
  turned,
  type Kind,
  type Props,
} from "./kinds.ts";
import { Held } from "./held.ts";
import { OPTIMISTIC } from "./laid.ts";
import { Opener, type Row } from "./opener.ts";
import { chosen, dropped, Levels, type Outline } from "./outline.ts";
import { clipped, covered, scalarAt, type Mark, type MarkValue, type Rich } from "./rich.ts";
import { Signal } from "./signal.ts";
import type { Title } from "./title.ts";
import { PAGE } from "./workspace.ts";

export type BlockId = Id<"blocks">;

/** A selection in a block's text, in UTF-16 units; a caret where `start` is `end`. */
export type Caret = { readonly start: number; readonly end: number };

/** A block where the list shows it: how deep, under which parent, and its number in a list. */
export type Entry = {
  readonly kind: "block";
  readonly id: BlockId;
  /** The block's key, the same while its insert's optimistic row becomes the row it landed. */
  readonly key: string;
  readonly parent: BlockId | null;
  readonly depth: number;
  readonly number: number;
  /** A toggle hiding what is under it. */
  readonly collapsed: boolean;
};

/** The menu open over the body: a slash command typed in a block, or the kinds to turn blocks into. */
export type Menu =
  | {
      readonly mode: "slash";
      readonly id: BlockId;
      /** Where its `/` stands. */
      readonly start: number;
      readonly query: string;
      /** The kind picked by the keyboard. */
      readonly index: number;
    }
  | { readonly mode: "turn"; readonly ids: readonly BlockId[] };

/**
 * Where the body's reads stand: asked, refused by the deployment (which the page shows in place
 * of its body), or shown, whole once every page has loaded and the list is no longer a prefix.
 */
export type Phase =
  | { readonly kind: "asked" }
  | { readonly kind: "refused"; readonly error: unknown }
  | { readonly kind: "shown"; readonly whole: boolean };

/** Where the body's writes stand: all answered, `running` still owed, or one refused. */
export type Save =
  | { readonly kind: "saved" }
  | { readonly kind: "queued"; readonly running: number }
  | { readonly kind: "failed"; readonly failure: Failure; readonly running: number };

/** A block as a copy holds it and a paste inserts it. */
export type Copied = {
  readonly type: string;
  readonly props: Props;
  readonly text: string;
  readonly marks: readonly Mark[];
};

/** A block as an app shows it: its row as last read and the input that shows and edits its text. */
export interface Shown {
  readonly id: BlockId;
  readonly key: string;
  readonly row: Row;
  /** The text the input shows. */
  readonly text: string;
  /** The text and marks the input shows. */
  readonly rich: Rich;
  /** Where the caret stands in the input, when it is there. */
  readonly caret: Caret | undefined;
  readonly writer: Title;
  read(row: Row): void;
  /** Writes `text` as what the input shows, reporting the write to its {@link Holder}. */
  type(text: string): void;
  /** Lays `text` into the input with the caret at `caret`, and writes it. */
  show(text: string, caret: Caret): void;
}

/** What a block reports to the editor that holds it. */
export interface Holder<B extends Shown> {
  /** A keystroke of `block` is being written by `write`. */
  written(block: B, write: Promise<void>): void;
  /** The block's input is in the page: a caret waiting for it is placed now. */
  attached(block: B): void;
}

/** How far the list was walked, to resume once the block it stopped at lands. */
type Frame = {
  readonly ids: readonly BlockId[];
  at: number;
  readonly parent: BlockId | null;
  readonly depth: number;
  number: number;
  /** Every page of the level has loaded: past its last block the list goes on. */
  readonly done: boolean;
};

type Laid = {
  readonly frames: Frame[];
  readonly seen: Set<BlockId>;
  readonly skipped: Set<BlockId>;
  walked: Entry[];
};

const saved: Save = { kind: "saved" };
const asked: Phase = { kind: "asked" };
const partial: Phase = { kind: "shown", whole: false };
const complete: Phase = { kind: "shown", whole: true };
const none: ReadonlySet<BlockId> = new Set();

function standing(left: Row, right: Row): boolean {
  return left.type === right.type && left.props.start === right.props.start;
}

/**
 * A page's body as its rows of blocks, the one model both editors share: it reads the body a level
 * at a time ({@link Levels}), keeps each block by the key it was made under, lays the list out, and
 * carries out each intent (Enter, Backspace, indenting, moving, formatting, pasting) as writes
 * through {@link Blocks}, each named by key and called at once, so the client lays its optimistic
 * rows before the next key (docs/spec/mutations/optimistic.yaml, Plain). An app supplies its blocks
 * ({@link Shown}) and where a caret can be placed; it renders what this holds.
 */
export abstract class Editor<B extends Shown> implements Holder<B> {
  readonly entries = new Signal<readonly Entry[]>([]);
  readonly phase = new Signal<Phase>(asked);
  readonly save = new Signal<Save>(saved);
  readonly menu = new Signal<Menu | null>(null);
  readonly selected = new Signal<ReadonlySet<BlockId>>(none);
  readonly folded = new Signal<ReadonlySet<BlockId>>(none);
  /** The page's first top-level block while it is a paragraph, the line the title field shows. */
  readonly head = new Signal<B | undefined>(undefined);

  readonly #blocks = new Held<B>();
  #outline: Outline | undefined;
  #read: readonly (readonly Row[])[] | undefined;
  #laid: Laid | undefined;
  #index = new Map<BlockId, number>();
  /** Where the caret goes once the block keyed `key` can take it. */
  #focus: { key: string; caret: Caret } | undefined;
  /** Where a block selection grows from. */
  #anchor: BlockId | undefined;
  /** Every write and intent still to settle. */
  readonly #intents = new Set<Promise<unknown>>();
  /** The failure shown: a block's, until that block writes again, or an intent's, until the next intent. */
  #failure: { failure: Failure; block: string | undefined } | undefined;
  readonly #levels: Levels;

  constructor(
    client: ConvexReactClient,
    readonly blocks: Blocks,
    readonly page: Id<"pages">,
    private readonly failures: Failures,
  ) {
    this.#levels = new Levels(
      (parent: BlockId | null, paginationOpts: PaginationOptions) =>
        new Opener(client.watchQuery(api.pages.blocks, { id: page, parent, paginationOpts })),
      PAGE,
      () => this.#sync(),
    );
  }

  /** The block the app shows for `row`, the first time a row of its key is read. */
  protected abstract make(row: Row): B;

  /** Puts the caret at `caret` of `block` if its input can take it now: whether it did. */
  protected abstract reach(block: B, caret: Caret): boolean;

  open(): void {
    this.#levels.start();
    this.#sync();
  }

  /** Settles once every keystroke and intent made so far is written. */
  async flush(): Promise<void> {
    await Promise.allSettled(this.#intents);
  }

  close(): void {
    this.#levels.close();
  }

  block(id: BlockId): B | undefined {
    return this.#blocks.get(id);
  }

  /** The block made under `key`, from its optimistic row on. */
  keyed(key: string): B | undefined {
    return this.#blocks.keyed(key);
  }

  /** The block the list shows under the id `id` names, read off the page. */
  decode(id: string): B | undefined {
    for (const entry of this.entries.get()) if (entry.id === id) return this.#blocks.get(entry.id);
    return undefined;
  }

  entry(id: BlockId): Entry | undefined {
    const at = this.#index.get(id);
    return at === undefined ? undefined : this.entries.get()[at];
  }

  /** The body's last top-level block, where an append or a drop with no place goes after. */
  get tail(): BlockId | undefined {
    return this.#outline?.order.at(-1);
  }

  /** The key a write names the block shown under `id` by; the body's place for none. */
  named(id: BlockId | null): string | null {
    return id === null ? null : (this.#blocks.get(id)?.key ?? null);
  }

  /** The reads taken, and the phase they leave the body in. */
  #sync(): void {
    const refusal = this.#take();
    const now = this.phase.get();
    if (refusal !== undefined) {
      if (now.kind !== "refused" || now.error !== refusal.error)
        this.phase.write({ kind: "refused", error: refusal.error });
      return;
    }
    this.phase.write(this.#read === undefined ? asked : this.#whole ? complete : partial);
  }

  /** Whether every page of the body has loaded: the list is no longer a prefix. */
  get #whole(): boolean {
    const snapshot = this.#levels.snapshot;
    return snapshot.kind === "read" && snapshot.whole;
  }

  /** Takes the outline's and the pages' latest answers: a refusal either answered instead. */
  #take(): { readonly error: unknown } | undefined {
    this.#levels.follow();
    this.#levels.loadMore();
    const snapshot = this.#levels.snapshot;
    if (snapshot.kind === "failed") return { error: snapshot.error };
    if (snapshot.kind === "asked") return this.#unload();
    const { pages, outline } = snapshot;
    const outlineMoved = outline !== this.#outline;
    this.#outline = outline;
    const before = this.#read;
    const pagesMoved =
      before === undefined ||
      before.length !== pages.length ||
      pages.some((page, at) => page !== before[at]);
    if (!outlineMoved && !pagesMoved) return undefined;
    this.#read = pages;
    if (
      outlineMoved ||
      before === undefined ||
      this.#outline === undefined ||
      pages.length < before.length
    )
      return this.#renew();
    let placed = false;
    for (const [at, was] of before.entries()) {
      const page = pages[at];
      if (page === was) continue;
      if (page === undefined || page.length !== was.length) return this.#renew();
      for (const [index, row] of page.entries())
        if (row._id !== was[index]?._id) return this.#renew();
      for (const row of page) {
        const block = this.#blocks.get(row._id);
        if (block === undefined) return this.#renew();
        if (block.row === row) continue;
        if (!standing(block.row, row)) placed = true;
        block.read(row);
      }
    }
    const laid = this.#laid;
    if (this.#grow(pages, before.length) || placed || laid === undefined) this.#walk();
    else this.#resume(laid);
    return undefined;
  }

  #unload(): undefined {
    this.#read = undefined;
    this.#laid = undefined;
    this.#blocks.clear();
    this.#index = new Map();
    if (this.entries.get().length > 0) this.entries.write([]);
    if (this.head.get() !== undefined) this.head.write(undefined);
    if (this.selected.get().size > 0) this.selected.write(none);
    if (this.menu.get() !== null) this.menu.write(null);
    return undefined;
  }

  /** Reads the pages after the first `from`: whether a block the list stopped at landed. */
  #grow(pages: readonly (readonly Row[])[], from: number): boolean {
    let landed = false;
    for (let at = from; at < pages.length; at++)
      for (const row of pages[at] ?? []) {
        if (!this.#blocks.has(row._id)) landed ||= this.#laid?.skipped.has(row._id) === true;
        this.#made(row);
      }
    return landed;
  }

  /**
   * The rows as the editor shows them, taken once both reads answered: each from the pages' latest
   * answer, never a copy kept from an earlier one, which the writes since would have outdated.
   */
  #renew(): undefined {
    const pages = this.#read;
    if (this.#outline === undefined || pages === undefined) return;
    for (const page of pages) for (const row of page) this.#made(row);
    this.#blocks.keep(pages.flat());
    this.#walk();
    const selected = this.selected.get();
    if ([...selected].some((id) => !this.#blocks.has(id)))
      this.selected.write(new Set([...selected].filter((id) => this.#blocks.has(id))));
    return undefined;
  }

  /** The block keyed as `row` is, made the first time a row of it is read, reading `row`. */
  #made(row: Row): B {
    const block = this.#blocks.keyed(row.key);
    if (block === undefined) {
      const made = this.make(row);
      this.#blocks.hold(made, row);
      return made;
    }
    this.#blocks.hold(block, row);
    block.read(row);
    return block;
  }

  #walk(): void {
    const order = this.#outline?.order;
    if (order === undefined) return;
    const was = this.entries.get();
    let last: BlockId | undefined;
    for (let at = was.length - 1; at >= 0 && last === undefined; at--) {
      const entry = was[at];
      if (entry !== undefined && this.#blocks.has(entry.id)) last = entry.id;
    }
    const previous = new Map(was.map((entry) => [entry.key, entry]));
    const laid: Laid = {
      frames: [
        {
          ids: order,
          at: 0,
          parent: null,
          depth: 0,
          number: 0,
          done: this.#outline?.level(null).done === true,
        },
      ],
      seen: new Set(),
      skipped: new Set(),
      walked: [],
    };
    const cut = this.#lay(laid, last, previous);
    if (cut !== undefined) laid.walked.length = cut;
    const next = laid.walked;
    this.#laid = cut === undefined ? laid : undefined;
    if (next.length !== was.length || next.some((entry, at) => entry !== was[at])) {
      this.#index = new Map(next.map((entry, at) => [entry.id, at]));
      this.entries.write(next);
    }
    this.#headed();
  }

  #resume(laid: Laid): void {
    const was = laid.walked;
    laid.walked = was.slice();
    this.#lay(laid, undefined);
    if (laid.walked.length === was.length) laid.walked = was;
    else {
      for (let at = was.length; at < laid.walked.length; at++) {
        const entry = laid.walked[at];
        if (entry !== undefined) this.#index.set(entry.id, at);
      }
      this.entries.write(laid.walked);
    }
    this.#headed();
  }

  /**
   * Walks the outline into entries, a folded toggle hiding what is under it. Until every page has
   * loaded it stops at the first block no page holds once `last` (the list's last block before) is
   * passed, or at the end of a level with pages still to load, its frames left there to resume, so the list is the in-order prefix of the loaded pages
   * (`docs/spec/principles.yaml`, Deterministic): where it stopped, or nothing when it reached the end.
   */
  #lay(
    laid: Laid,
    last: BlockId | undefined,
    previous?: ReadonlyMap<string, Entry>,
  ): number | undefined {
    const whole = this.#whole;
    const folded = this.folded.get();
    const { frames, seen } = laid;
    let passed = last === undefined;
    let missing: number | undefined;
    for (let frame = frames.at(-1); frame !== undefined; frame = frames.at(-1)) {
      const id = frame.ids[frame.at];
      if (id === undefined) {
        // A level with pages still to load ends the list as a block no page holds does.
        if (!frame.done && !whole) {
          missing ??= laid.walked.length;
          if (passed) return undefined;
        }
        frames.pop();
        continue;
      }
      const block = this.#blocks.get(id);
      if (block === undefined) {
        if (!whole) missing ??= laid.walked.length;
        if (!whole && passed) return undefined;
        laid.skipped.add(id);
      }
      frame.at++;
      if (block === undefined || seen.has(id)) continue;
      seen.add(id);
      const { row } = block;
      if (id === last) passed = true;
      frame.number = numbered(frame.number, row.type, row.props.start);
      const { parent, depth, number } = frame;
      const collapsed = row.type === "toggleListItem" && folded.has(id);
      const kept = previous?.get(block.key);
      laid.walked.push(
        kept !== undefined &&
          kept.id === id &&
          kept.parent === parent &&
          kept.depth === depth &&
          kept.number === number &&
          kept.collapsed === collapsed
          ? kept
          : { kind: "block", id, key: block.key, parent, depth, number, collapsed },
      );
      if (!collapsed)
        frames.push({
          ids: this.#outline?.children(id) ?? [],
          at: 0,
          parent: id,
          depth: depth + 1,
          number: 0,
          done:
            row.nested !== true ||
            id.startsWith(OPTIMISTIC) ||
            this.#outline?.level(id).done === true,
        });
    }
    return passed ? undefined : missing;
  }

  /** The head as the list now stands, and a caret waiting for a block the list now shows. */
  #headed(): void {
    const first = this.#outline?.order[0];
    const block = first === undefined ? undefined : this.#blocks.get(first);
    // An order whose first block has not loaded is not a page without a head: dropping the line
    // under the title would collapse the caret on it.
    if (first === undefined || block !== undefined) {
      const head = block?.row.type === "paragraph" ? block : undefined;
      if (this.head.get() !== head) this.head.write(head);
    }
    const focus = this.#focus;
    const aimed = focus === undefined ? undefined : this.#blocks.keyed(focus.key);
    if (focus !== undefined && aimed !== undefined && this.reach(aimed, focus.caret))
      this.#focus = undefined;
  }

  toggle(id: BlockId): void {
    const next = new Set(this.folded.get());
    if (!next.delete(id)) next.add(id);
    this.folded.write(next);
    this.#walk();
  }

  attached(block: B): void {
    const focus = this.#focus;
    if (focus?.key === block.key && this.reach(block, focus.caret)) this.#focus = undefined;
  }

  /** Puts the caret at `caret` of `id` now, or once its input can take it. */
  focus(id: BlockId, caret: Caret): void {
    const block = this.#blocks.get(id);
    if (block !== undefined) this.#aim(block.key, caret);
  }

  /** Puts the caret at `caret` of the block keyed `key` now, or once its input can take it. */
  #aim(key: string, caret: Caret): void {
    const block = this.#blocks.keyed(key);
    if (block !== undefined && this.reach(block, caret)) {
      this.#focus = undefined;
      return;
    }
    this.#focus = { key, caret };
    if (block !== undefined && this.#index.has(block.id)) this.unreached(block);
  }

  /** The block a caret waits for is in the list but its input is not: an app scrolls to it. */
  protected unreached(_block: B): void {}

  /** The block that shows text before `id` in the list. */
  previous(id: BlockId): B | undefined {
    const entries = this.entries.get();
    for (let at = (this.#index.get(id) ?? 0) - 1; at >= 0; at--) {
      const block = this.#blocks.get(entries[at]?.id ?? id);
      if (block !== undefined && !solid.has(block.row.type)) return block;
    }
    return undefined;
  }

  /** The block that shows text after `id` in the list. */
  following(id: BlockId): B | undefined {
    const entries = this.entries.get();
    for (let at = (this.#index.get(id) ?? entries.length) + 1; at < entries.length; at++) {
      const block = this.#blocks.get(entries[at]?.id ?? id);
      if (block !== undefined && !solid.has(block.row.type)) return block;
    }
    return undefined;
  }

  /** The blocks under `id` in the outline. */
  children(id: BlockId): readonly BlockId[] {
    return this.#outline?.children(id) ?? [];
  }

  /** A block's keystroke is being written by `write`: a failure stays shown until that block writes again. */
  written(block: B, write: Promise<void>): void {
    void this.#track(write, block.key);
  }

  #track<T>(write: Promise<T>, block?: string): Promise<T | undefined> {
    if (this.#failure !== undefined && this.#failure.block === block) this.#failure = undefined;
    const run = write.then(
      (value) => {
        if (block !== undefined && this.#failure?.block === block) this.#failure = undefined;
        return value;
      },
      (error: unknown) => {
        this.#failure = { failure: this.refusal(error), block };
        return undefined;
      },
    );
    const settled = run.finally(() => {
      this.#intents.delete(settled);
      this.#status();
    });
    this.#intents.add(settled);
    this.#status();
    return settled;
  }

  /**
   * Runs `intent` now, its failure shown if it fails. It calls its writes as it is made, as a
   * keystroke does: the client runs a device's writes in the order they were called and lays each
   * one's optimistic update at its call (docs/spec/mutations/optimistic.yaml, Plain), so the next
   * key lands in the rows the intent left.
   */
  protected run<T>(intent: () => Promise<T>): Promise<T | undefined> {
    return this.#track(intent());
  }

  /** A refused write as the editor says it: a block deleted first is the block's, not the page's. */
  refusal(error: unknown): Failure {
    const failure = this.failures.decode(error);
    return failure.code === "NOT_FOUND"
      ? { kind: "said", code: failure.code, message: "Someone deleted that block first." }
      : failure;
  }

  #status(): void {
    const failed = this.#failure;
    const running = this.#intents.size;
    const next: Save =
      failed !== undefined
        ? { kind: "failed", failure: failed.failure, running }
        : running > 0
          ? { kind: "queued", running }
          : saved;
    const current = this.save.get();
    if (
      current.kind === next.kind &&
      (current.kind === "saved" || (next.kind !== "saved" && current.running === next.running)) &&
      (current.kind !== "failed" || next.kind !== "failed" || current.failure === next.failure)
    )
      return;
    this.save.write(next);
  }

  /** Clears the failure shown and writes again each block whose keystroke was refused. */
  retry(): void {
    this.#failure = undefined;
    this.#status();
    for (const block of this.#blocks.values()) if (block.writer.failed) block.type(block.text);
  }

  /** Puts the caret at `caret` of the block keyed `key` now, or once its input can take it. */
  protected aim(key: string, caret: Caret): void {
    this.#aim(key, caret);
  }

  /**
   * The input of `block` now shows `text` with the caret at `caret`, written by the block itself: a
   * markdown shortcut at its start or a slash opens what they ask for.
   */
  typed(block: B, text: string, caret: Caret): void {
    if (!this.#shortcut(block, text, caret)) this.slashed(block, text, caret);
  }

  /** A slash at a block's start or after a space opens the menu; anything else closes it. */
  protected slashed(block: B, text: string, caret: Caret): void {
    const open = caret.start === caret.end ? slashed(text, caret.start) : undefined;
    const current = this.menu.get();
    if (open === undefined) {
      if (current?.mode === "slash") this.menu.write(null);
      return;
    }
    const { start, query } = open;
    if (
      current?.mode === "slash" &&
      current.id === block.id &&
      current.start === start &&
      current.query === query
    )
      return;
    this.menu.write({ mode: "slash", id: block.id, start, query, index: 0 });
  }

  /** Moves the slash menu's pick by `by` among `count` kinds. */
  step(by: number, count: number): void {
    const current = this.menu.get();
    if (current?.mode !== "slash" || count === 0) return;
    this.menu.write({ ...current, index: (current.index + by + count) % count });
  }

  dismiss(): void {
    if (this.menu.get() !== null) this.menu.write(null);
  }

  /**
   * A markdown shortcut typed at the start of a paragraph: the block becomes its kind, the input
   * dropping the prefix now so keystrokes typed after it diff against the stripped text.
   */
  #shortcut(block: B, text: string, caret: Caret): boolean {
    if (block.row.type !== "paragraph" || caret.start !== caret.end) return false;
    const prefix = text.slice(0, caret.start);
    const kind = shortcuts.get(prefix);
    if (kind === undefined) return false;
    this.dismiss();
    block.show(text.slice(prefix.length), { start: 0, end: 0 });
    const props = turned(block.row.props, kind.type, kind.props);
    void this.run(() => this.blocks.convert(block.key, kind.type, props, prefix));
    return true;
  }

  /** The slash's block, with the `/` and what was typed after it dropped from its text, and where it stood. */
  unslash(): { block: B; from: number } | undefined {
    const open = this.menu.get();
    if (open?.mode !== "slash") return undefined;
    this.menu.write(null);
    const block = this.#blocks.get(open.id);
    if (block === undefined) return undefined;
    const typed = block.text;
    const end = Math.min(block.caret?.end ?? typed.length, typed.length);
    // A command typed mid-line takes the space that set it off with it.
    const from = open.start > 0 && typed[open.start - 1] === " " ? open.start - 1 : open.start;
    if (from < end) block.show(typed.slice(0, from) + typed.slice(end), { start: from, end: from });
    return { block, from };
  }

  /** The menu's choice: each block it was opened over becomes `kind`. */
  choose(kind: Kind): void {
    const open = this.menu.get();
    if (open === null) return;
    if (open.mode === "turn") {
      this.menu.write(null);
      for (const id of open.ids) this.set(id, kind.type, kind.props);
      return;
    }
    const block = this.#blocks.get(open.id);
    if (block === undefined) return this.dismiss();
    if (open.start === 0 && kind.type !== "divider") {
      this.menu.write(null);
      const typed = block.text;
      const end = Math.min(block.caret?.end ?? typed.length, typed.length);
      block.show(typed.slice(end), { start: 0, end: 0 });
      const props = turned(block.row.props, kind.type, kind.props);
      void this.run(() => this.blocks.convert(block.key, kind.type, props, typed.slice(0, end)));
      return;
    }
    const at = this.unslash()?.from ?? 0;
    if (kind.type !== "divider") {
      this.set(block.id, kind.type, kind.props);
      this.#aim(block.key, { start: at, end: at });
      return;
    }
    const parent = this.named(this.entry(block.id)?.parent ?? null);
    void this.run(() =>
      this.blocks.insert({ parent, after: block.key }, crypto.randomUUID(), "divider", {}, ""),
    );
  }

  /**
   * Enter at `caret`: a slash menu open over the block takes its highlighted kind, an empty list
   * item leaves its list, and anything else splits there.
   */
  enter(block: B, caret: Caret): void {
    const open = this.menu.get();
    const kind =
      open?.mode === "slash" && open.id === block.id ? matching(open.query)[open.index] : undefined;
    if (kind !== undefined) return this.choose(kind);
    this.dismiss();
    const { row } = block;
    let text = block.text;
    if (caret.start !== caret.end) {
      text = text.slice(0, caret.start) + text.slice(caret.end);
      block.show(text, { start: caret.start, end: caret.start });
    }
    if (text === "" && lists.has(row.type)) {
      if ((this.entry(block.id)?.depth ?? 0) > 0) this.outdent(block);
      else this.set(block.id, "paragraph", {});
      return;
    }
    const at = Math.min(caret.start, text.length);
    const { rich } = block;
    const marks = rich.text === text ? clipped(rich.marks, scalarAt(text, at), Infinity) : [];
    const key = crypto.randomUUID();
    void this.run(async () => {
      const made = this.blocks.split(block.key, at, key, continued(row.type, row.props), text);
      this.#aim(key, { start: 0, end: 0 });
      const marked =
        marks.length > 0 ? this.blocks.edit(key, { text: text.slice(at), marks }) : null;
      await made;
      await marked;
    });
  }

  /** Backspace at a block's start: a block other than a paragraph becomes one, a paragraph joins the one before. */
  backspace(block: B): void {
    if (block.row.type !== "paragraph") {
      this.set(block.id, "paragraph", {});
      return;
    }
    const into = this.previous(block.id);
    if (into === undefined) return;
    const at = into.text.length;
    void this.run(async () => {
      const merged = this.blocks.merge(block.key, into.key);
      this.#aim(into.key, { start: at, end: at });
      await merged;
    });
  }

  /** Delete at a block's end: the next block that shows text joins it. */
  join(block: B): void {
    const next = this.following(block.id);
    if (next === undefined) return;
    const at = block.text.length;
    void this.run(async () => {
      const merged = this.blocks.merge(next.key, block.key);
      this.#aim(block.key, { start: at, end: at });
      await merged;
    });
  }

  indent(block: B): void {
    if (this.#outline?.siblings(block.row.parent ?? null)[0] === block.id) return;
    void this.run(() => this.blocks.indent(block.key));
  }

  outdent(block: B): void {
    if (block.row.parent === undefined) return;
    void this.run(() => this.blocks.outdent(block.key));
  }

  /** Whether `key` covers every character from `caret`'s start to its end in the block's text. */
  marked(block: B, key: string, caret: Caret): boolean {
    return covered(block.rich, key, caret.start, caret.end);
  }

  /** Sets `key` to `value` over `caret`, or clears it there when it is already set throughout. */
  mark(block: B, caret: Caret, key: string, value: MarkValue = true): void {
    if (caret.start >= caret.end) return;
    const clear = value === true && this.marked(block, key, caret);
    const base = block.text;
    void this.run(() =>
      this.blocks.mark(block.key, base, caret.start, caret.end, key, clear ? null : value),
    );
  }

  set(id: BlockId, type: string, props: Props): void {
    const block = this.#blocks.get(id);
    if (block === undefined) return;
    const next = turned(block.row.props, type, props);
    void this.run(() => this.blocks.set(block.key, type, next));
  }

  check(id: BlockId): void {
    const block = this.#blocks.get(id);
    if (block === undefined) return;
    const { type, props } = block.row;
    void this.run(() =>
      this.blocks.set(block.key, type, { ...props, checked: props.checked !== true }),
    );
  }

  /** The cell at `column` of the table row keyed `row` set to `text`, unless it already holds it. */
  cell(id: BlockId, row: string, column: number, text: string): void {
    const block = this.#blocks.get(id);
    if (block === undefined) return;
    const rows: Infer<typeof tableRows> = block.row.table ?? [];
    const held = rows.find((line) => line._id === row)?.cells[column];
    if (held === undefined || held === text) return;
    void this.run(() => this.blocks.cell(block.key, row, column, text));
  }

  /**
   * A paragraph at the end of the body, where a click below the last block writes, the caret in it
   * as its optimistic row shows; the last block itself when it is an empty paragraph.
   */
  append(): void {
    const last = this.tail;
    const tail = last === undefined ? undefined : this.#blocks.get(last);
    if (tail !== undefined && tail.row.type === "paragraph" && tail.text === "") {
      this.#aim(tail.key, { start: 0, end: 0 });
      return;
    }
    const key = crypto.randomUUID();
    void this.run(async () => {
      const after = this.named(last ?? null);
      const made = this.blocks.insert({ parent: null, after }, key, "paragraph", paragraph, "");
      this.#aim(key, { start: 0, end: 0 });
      await made;
    });
  }

  /** Whether `target` is `id` or sits beneath it. */
  within(id: BlockId, target: BlockId | null): boolean {
    for (let at = target; at !== null; at = this.entry(at)?.parent ?? null)
      if (at === id) return true;
    return false;
  }

  /**
   * Moves `id`, with everything under it, to the gap `gap` of the list without them, as
   * {@link dropped} places it.
   */
  moveTo(id: BlockId, gap: number): void {
    const rest = this.entries.get().filter((entry) => !this.within(id, entry.id));
    const { parent, after } = dropped(rest, gap);
    const key = this.named(id);
    if (key === null || this.within(id, parent)) return;
    void this.run(() => this.blocks.move(key, this.named(parent), this.named(after)));
  }

  clear(): void {
    if (this.selected.get().size > 0) this.selected.write(none);
  }

  /** Selects `id` alone, or with `extend` every block from where the selection grew to `id`. */
  select(id: BlockId, extend = false): void {
    const anchor = extend ? (this.#anchor ?? id) : id;
    this.#anchor = anchor;
    const from = this.#index.get(anchor);
    const to = this.#index.get(id);
    if (from === undefined || to === undefined) return;
    const ids = this.entries
      .get()
      .slice(Math.min(from, to), Math.max(from, to) + 1)
      .map((entry) => entry.id);
    this.selected.write(new Set(ids));
  }

  /** Moves the selection's free end one block toward `by` (−1 up, 1 down). */
  extend(by: number): void {
    const selected = this.selected.get();
    const anchor = this.#anchor;
    if (anchor === undefined || selected.size === 0) return;
    const indices = [...selected].map((id) => this.#index.get(id) ?? 0);
    const low = Math.min(...indices);
    const high = Math.max(...indices);
    const head = (this.#index.get(anchor) ?? low) === low ? high : low;
    const entries = this.entries.get();
    const next = entries[Math.max(0, Math.min(entries.length - 1, head + by))];
    if (next !== undefined) this.select(next.id, true);
  }

  /** Adds `id` to the selection, or takes it out. */
  flip(id: BlockId): void {
    const next = new Set(this.selected.get());
    if (!next.delete(id)) next.add(id);
    this.selected.write(next);
  }

  /** The selected blocks in the list's order, each without those under a selected parent. */
  get chosen(): BlockId[] {
    return chosen(this.entries.get(), this.selected.get());
  }

  /** The selected blocks as a copy holds them. */
  get copied(): Copied[] {
    return this.chosen.flatMap((id) => {
      const block = this.#blocks.get(id);
      if (block === undefined) return [];
      const { text, marks } = block.rich;
      return [{ type: block.row.type, props: block.row.props, text, marks }];
    });
  }

  remove(): void {
    const keys = this.chosen.flatMap((id) => this.named(id) ?? []);
    this.clear();
    if (keys.length > 0) void this.run(() => this.blocks.remove(keys));
  }

  /** Every selected block turned into `type`. */
  turn(type: string, props: Props): void {
    for (const id of this.chosen) this.set(id, type, props);
  }

  /**
   * Inserts `rows` after `after` (the end of the body when null) beside it, each with its marks, the
   * caret at the end of the last.
   */
  insert(after: BlockId | null, rows: readonly Copied[]): void {
    const start = after ?? this.tail ?? null;
    const parent = this.named(start === null ? null : (this.entry(start)?.parent ?? null));
    let previous = this.named(start);
    const written: Promise<unknown>[] = [];
    for (const row of rows) {
      const key = crypto.randomUUID();
      written.push(
        this.blocks.insert({ parent, after: previous }, key, row.type, row.props, row.text),
      );
      if (row.marks.length > 0)
        written.push(this.blocks.edit(key, { text: row.text, marks: [...row.marks] }));
      previous = key;
    }
    const end = rows.at(-1)?.text.length ?? 0;
    if (previous !== null) this.#aim(previous, { start: end, end });
    void this.run(() => Promise.all(written));
  }
}
