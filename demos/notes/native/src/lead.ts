import { api } from "$convex/_generated/api";
import type { ComponentRef } from "react";
import type { TextInput } from "react-native";

import type { Block, BlockId, Body, Private } from "./body";
import { client } from "./client";

import { paragraph } from "../../lib/kinds";
import { mapped, type Mark, type Rich } from "../../lib/rich";
import { Signal } from "../../lib/signal";
import { Title } from "../../lib/title";

type Input = ComponentRef<typeof TextInput>;
type Caret = { start: number; end: number };

/** What the lead field shows: the title, and on the line under it the head's text, if any. */
export type Lines = { readonly title: string; readonly line: Rich | undefined };

/**
 * A head this field inserted (Enter in the title): the keys typed on its line are written to it,
 * each as its own call once the insert has answered its id, until its row is the head's.
 */
type Inserted = {
  readonly id: Promise<BlockId>;
  minted: BlockId | undefined;
  readonly writer: Title;
};

/**
 * The field's second line: the body's head, a head inserted and still to become it, or the head
 * joined to the title, shown in neither place until its removal lands.
 */
type LeadState =
  | { readonly kind: "head" }
  | { readonly kind: "inserted"; readonly inserted: Inserted }
  | { readonly kind: "joined"; readonly gone: Block };

const UNMARKED: Mark[] = [];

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
  readonly title: Title;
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
  #caret = 0;
  #head: Block | undefined;
  #unview: () => void = () => undefined;
  #state: LeadState = { kind: "head" };
  readonly #stops: (() => void)[] = [];

  constructor(
    private readonly body: Body,
    private readonly sealed: Private | null,
  ) {
    this.title = new Title(({ base, next }) =>
      sealed === null
        ? client.mutation(api.pages.editTitle, {
            id: body.page,
            title: next,
            ...(base === undefined ? {} : { base }),
          })
        : client.mutation(api.pages.sealTitle, { space: body.space, id: body.page, sealed: next }),
    );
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

  /** A read of the page's title. */
  read(title: string): void {
    this.title.read(title);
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
    const writer = this.#state.kind === "inserted" ? this.#state.inserted.writer : undefined;
    if (writer !== undefined) this.#watch(writer.type(writer.draft));
  }

  /** The field now shows `next`. */
  change(next: string): void {
    const before = this.text;
    this.#shown = next;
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
    const pending = this.#state.kind === "inserted" ? this.#state.inserted : undefined;
    const head = this.#head;
    if (!next.includes("\n")) {
      if (pending !== undefined) this.#watch(pending.writer.type(next));
      else if (head !== undefined) this.body.key(head, next, at + inserted.length);
      return;
    }
    if (pending === undefined && head !== undefined && inserted === "\n" && removed === 0) {
      head.selection = { start: at, end: at };
      this.body.enter(head);
      return;
    }
    const [first = "", ...rest] = next.split("\n");
    if (pending !== undefined) {
      this.#watch(pending.writer.type(first));
      void pending.id.then((id) => {
        const [head = "", ...more] = rest;
        void this.body
          .place(id, head, more)
          .at(-1)
          ?.then((last) => this.body.focus(last, 0));
      });
    } else if (head !== undefined) this.body.typed(head, next);
  }

  /** New paragraphs of `texts` at the top of the page, the first the head. */
  #open(texts: readonly string[]): void {
    const [first = "", ...rest] = texts;
    const [id] = this.body.place(null, first, rest);
    const sealed = this.sealed;
    const inserted: Inserted = {
      id,
      minted: undefined,
      writer: new Title(async ({ base, next }) => {
        const minted = await id;
        const current = this.body.keyed(minted)?.id ?? minted;
        if (sealed === null)
          return client.mutation(api.blocks.type, {
            id: current,
            text: next,
            ...(base === undefined ? {} : { base }),
          });
        const value = { content: { text: next, marks: UNMARKED }, props: paragraph };
        return sealed.written.write(
          minted,
          { type: "paragraph", value },
          client.mutation(api.blocks.sealedWrite, {
            space: sealed.space,
            id: current,
            type: "paragraph",
            sealed: value,
          }),
        );
      }, first),
    };
    this.#state = { kind: "inserted", inserted };
    inserted.writer.subscribe(() => this.#update());
    void id.then(
      (minted) => {
        inserted.minted = minted;
        this.#update();
      },
      () => this.failed.write(true),
    );
    this.#update();
  }

  /** Backspace at the start of the head's line: its text joins the title's end. */
  #join(): void {
    const state = this.#state;
    this.#state = { kind: "head" };
    if (state.kind === "inserted") {
      void state.inserted.id.then((id) => this.body.discard(id));
      return;
    }
    const head = this.#head;
    if (head === undefined) return;
    this.#state = { kind: "joined", gone: head };
    void this.body.join(head).then((dropped) => {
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

  /** The line the field shows under the title, and the inserted head, until its row is the head's. */
  #line2(): Rich | undefined {
    const state = this.#state;
    if (state.kind === "inserted") {
      const pending = state.inserted;
      const minted = pending.minted;
      const block = minted === undefined ? undefined : this.body.keyed(minted);
      if (
        block === undefined ||
        pending.writer.pending ||
        pending.writer.failed ||
        block.text !== pending.writer.draft ||
        block !== this.#head
      )
        return { text: pending.writer.draft, marks: UNMARKED };
      this.#state = { kind: "head" };
    }
    if (state.kind === "joined") return undefined;
    return this.#head?.rich;
  }

  #update(): void {
    if (this.#changing) return;
    const line = this.#line2();
    const title = this.title.draft;
    const state = this.#state;
    const minted = state.kind === "inserted" ? state.inserted.minted : undefined;
    this.hides.write(
      state.kind === "joined"
        ? state.gone.id
        : state.kind === "head"
          ? this.#head?.id
          : minted === undefined
            ? undefined
            : this.body.keyed(minted)?.id,
    );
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
