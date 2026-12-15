import type { ComponentRef } from "react";
import type { TextInput } from "react-native";

import type { Block, BlockId, Body } from "./body";
import { client } from "./client";

import { mapped, rebased, type Rich } from "../../lib/rich";
import { Signal } from "../../lib/signal";
import { PageTitle } from "../../lib/titles";

type Input = ComponentRef<typeof TextInput>;
type Caret = { start: number; end: number };

/** What the lead field shows: the title, and on the line under it the head's text, if any. */
export type Lines = { readonly title: string; readonly line: Rich | undefined };

/**
 * The field's second line: the body's head, or the head joined to the title, shown in neither place
 * until its removal lands.
 */
type LeadState = { readonly kind: "head" } | { readonly kind: "joined"; readonly gone: Block };

/**
 * The UTF-16 units `from` to `to` of `before` replaced by `inserted` to make `next`. A pure
 * insertion whose text repeats what stands before it (Enter at a title's end and at the start of
 * the line under it make one text) fits several places; it is placed no later than the caret the
 * field had.
 */
function spliced(before: string, next: string, caret: number) {
  let from = 0;
  while (from < before.length && from < next.length && before[from] === next[from]) from++;
  let suffix = 0;
  while (
    suffix + from < before.length &&
    suffix + from < next.length &&
    before[before.length - suffix - 1] === next[next.length - suffix - 1]
  )
    suffix++;
  let to = before.length - suffix;
  const length = next.length - suffix - from;
  if (to === from)
    while (from > caret && from > 0 && before[from - 1] === next[from - 1 + length]) {
      from--;
      to--;
    }
  return {
    from,
    to,
    inserted: next.slice(from, from + length),
  };
}

/**
 * The page's title and its first block of text as one field, as Apple Notes keeps a note's title
 * on its first line: the first line is the title and the line under it the head, the page's first
 * top-level block while it is a paragraph. Enter in the title opens a line in the same field and
 * never moves the caret to another input (an Android keyboard drops a key in flight when the focus
 * moves). Each keystroke is written at once as its own call with its base: a title edit, a head
 * keystroke, or a structural edit of the blocks (a new head, a split, the head joined to the title).
 */
export class Lead {
  readonly title: PageTitle;
  readonly lines: Signal<Lines>;
  /** The block whose row the field shows, which the block list leaves out. */
  readonly hides = new Signal<BlockId | undefined>(undefined);
  readonly failed = new Signal(false);
  #input: Input | null = null;
  #focusing: Caret | undefined;
  #placing: Caret | undefined;
  #focused = false;
  /** Whether a change is being written, which the field shows once it all is. */
  #changing = false;
  /** The text the field shows, as it last reported or was last given. */
  #shown = "";
  /**
   * The text the field last reported, which a keystroke it makes over a text it refused derives
   * from: a structural write that leaves the lines as they stood (Return in the title opening a
   * head) gives the field nothing new, so it keeps the Return's text and types over it.
   */
  #reported: string | undefined;
  #caret = 0;
  #head: Block | undefined;
  #unview: () => void = () => undefined;
  #state: LeadState = { kind: "head" };
  readonly #stops: (() => void)[] = [];

  constructor(private readonly body: Body) {
    this.title = new PageTitle(client, body.space, body.page);
    this.lines = new Signal<Lines>({ title: "", line: undefined });
    this.#stops.push(
      this.title.subscribe(() => this.#update()),
      body.head.subscribe(() => this.#rehead()),
      body.entries.subscribe(() => this.#update()),
    );
    this.#rehead();
  }

  close(): void {
    for (const stop of this.#stops.splice(0)) stop();
    this.#unview();
  }

  /** The text the field shows. */
  get text(): string {
    const { title, line } = this.lines.get();
    return line === undefined ? title : `${title}\n${line.text}`;
  }

  /** Whether the field shows the block `id` on its second line. */
  holds(id: BlockId): boolean {
    return this.#state.kind === "head" && this.#head?.id === id;
  }

  attach(input: Input | null): void {
    this.#input = input;
    const focusing = this.#focusing;
    if (input === null || focusing === undefined) return;
    this.#focusing = undefined;
    input.focus();
    input.setSelection(focusing.start, focusing.end);
  }

  /**
   * The caret at the offsets `start` to `end` of the head's text, laid at once and again as the
   * field reports focus and commits the next text it shows: a merge's text can reach the native
   * field after this call, and a field taking focus moves its caret.
   */
  focus(start: number, end = start): void {
    const shift = this.title.draft.length + 1;
    const caret = { start: start + shift, end: end + shift };
    this.#caret = caret.start;
    this.#placing = caret;
    if (this.#input === null) {
      this.#focusing = caret;
      return;
    }
    this.#input.focus();
    this.#input.setSelection(caret.start, caret.end);
  }

  focused(focused: boolean): void {
    this.#focused = focused;
    if (focused) this.place();
    else this.#placing = undefined;
  }

  select(start: number): void {
    this.#caret = start;
  }

  /** Lays the caret where a read that changed the text under it moved it. */
  place(): void {
    const placing = this.#placing;
    if (placing === undefined) return;
    if (this.#focused) this.#placing = undefined;
    this.#input?.setSelection(placing.start, placing.end);
  }

  retry(): void {
    this.failed.write(false);
    this.#watch(this.title.type(this.title.draft));
  }

  /** The field now shows `next`. */
  change(reported: string): void {
    const before = this.text;
    const kept = rebased(before, this.#reported ?? before, reported);
    this.#reported = reported;
    this.#shown = reported;
    const next = kept?.text ?? reported;
    if (kept !== undefined) this.#caret = Math.max(0, kept.caret - (next.length - before.length));
    if (next === before) return;
    this.#changing = true;
    try {
      this.#changed(before, next);
    } finally {
      this.#changing = false;
    }
    this.#update();
  }

  #changed(before: string, next: string): void {
    const { from, to, inserted } = spliced(before, next, this.#caret);
    this.#caret = from + inserted.length;
    const { title, line } = this.lines.get();
    if (line === undefined || to <= title.length) {
      const [first = "", ...rest] = next
        .slice(0, next.length - (line === undefined ? 0 : before.length - title.length))
        .split("\n");
      if (first !== title) this.#watch(this.title.type(first));
      const head = this.#head;
      if (
        line !== undefined &&
        head !== undefined &&
        rest.length === 1 &&
        head.text === "" &&
        head.row.type === "paragraph"
      ) {
        // An empty head takes the line Return opened, as Kotlin's `splitFromTitle` does: one
        // block, the one the field already shows, and no insert the screen never shows.
        const [tail = ""] = rest;
        if (tail !== "") this.body.key(head, tail, 0);
        this.focus(0);
        return;
      }
      if (rest.length > 0) this.#open(rest);
      return;
    }
    if (from <= title.length) {
      const [first = "", ...rest] = next.split("\n");
      this.#join();
      this.#watch(this.title.type(first));
      if (rest.length > 0) this.#open(rest);
      return;
    }
    this.#line(next.slice(title.length + 1), from - title.length - 1, inserted, to - from);
  }

  /** A change to the head's line, which `next` it now shows: `inserted` at `at` over `removed` units. */
  #line(next: string, at: number, inserted: string, removed: number): void {
    const head = this.#head;
    if (head === undefined) return;
    if (!next.includes("\n")) {
      this.body.key(head, next, at + inserted.length);
      return;
    }
    if (inserted === "\n" && removed === 0) {
      head.selection = { start: at, end: at };
      this.body.enter(head, head.selection);
      return;
    }
    this.body.changed(head, next);
  }

  /**
   * New paragraphs of `texts` at the top of the page, the first the head: each insert lays its row
   * as it is called (lib/laid.ts), so the body's head is the first before this returns.
   */
  #open(texts: readonly string[]): void {
    const [first = "", ...rest] = texts;
    this.body.place(null, first, rest, rest.length > 0);
  }

  /** Backspace at the start of the head's line: its text joins the title's end. */
  #join(): void {
    this.#state = { kind: "head" };
    const head = this.#head;
    if (head === undefined) return;
    this.#state = { kind: "joined", gone: head };
    void this.body.dissolve(head).then((dropped) => {
      const now = this.#state;
      if (dropped !== undefined || now.kind !== "joined" || now.gone !== head) return;
      this.#state = { kind: "head" };
      this.#update();
    });
  }

  #watch(write: Promise<void>): void {
    this.failed.write(false);
    write.then(
      () => this.#update(),
      () => this.failed.write(true),
    );
  }

  #rehead(): void {
    const head = this.body.head.get();
    if (this.#state.kind === "joined" && head !== this.#state.gone) this.#state = { kind: "head" };
    if (head !== this.#head) {
      this.#unview();
      this.#head = head;
      this.#unview = head?.view.subscribe(() => this.#update()) ?? (() => undefined);
    }
    this.#update();
  }

  #update(): void {
    if (this.#changing) return;
    const state = this.#state;
    const line = state.kind === "joined" ? undefined : this.#head?.rich;
    const title = this.title.draft;
    this.hides.write(state.kind === "joined" ? state.gone.id : this.#head?.id);
    const was = this.lines.get();
    if (was.title === title && same(was.line, line)) return;
    const text = line === undefined ? title : `${title}\n${line.text}`;
    if (this.#placing !== undefined || (this.#focused && text !== this.#shown)) {
      const caret = mapped(text, this.#shown, this.#caret);
      this.#caret = caret;
      this.#placing = { start: caret, end: caret };
    }
    this.#shown = text;
    this.lines.write({ title, line });
  }
}

function same(left: Rich | undefined, right: Rich | undefined): boolean {
  if (left === right) return true;
  if (left === undefined || right === undefined) return false;
  return left.text === right.text && left.marks === right.marks;
}
