import type { FunctionReturnType } from "convex/server";

import type { api } from "~convex/_generated/api";
import type { Id } from "~convex/_generated/dataModel";

import type { Props } from "../../../lib/kinds";
import { typed, type Rich } from "../../../lib/rich";
import { Title } from "../../../lib/title";
import { caretOf, lay, place, textOf, type Caret } from "../editor/text";
import { Signal } from "../../../lib/signal";
import type { Blocks } from "./blocks";

/** A block's row as `pages:blocks` answers it. */
export type BlockRow = FunctionReturnType<typeof api.pages.blocks>["page"][number];

/** What a block's chrome renders: its type, props and table, one object while they are unchanged. */
export type Look = {
  readonly type: string;
  readonly props: Props;
  readonly table: unknown;
};

/**
 * A row's text and props as the editor shows them: a shared block's own, a private one's opened
 * `sealed` value, which holds both (`convex/schema.ts`).
 */
export function opened(row: BlockRow): { readonly content: Rich; readonly props: Props } {
  return row.sealed ?? row;
}

/** What a block reports to the body that holds it. */
export interface Holder {
  /** The block's input is in the page: a caret waiting for it is placed now. */
  attached(block: Block): void;
  /** The block's writer started (`true`) or finished (`false`) writing. */
  writing(block: Block, writing: boolean): void;
  failed(error: unknown): void;
}

/** Where `caret` lands once the text `was` became `now`: past the change it moves with it. */
function mapped(was: string, now: string, caret: Caret): Caret {
  let prefix = 0;
  while (prefix < was.length && prefix < now.length && was[prefix] === now[prefix]) prefix++;
  let suffix = 0;
  while (
    suffix + prefix < was.length &&
    suffix + prefix < now.length &&
    was[was.length - 1 - suffix] === now[now.length - 1 - suffix]
  )
    suffix++;
  const at = (offset: number) =>
    offset <= prefix
      ? offset
      : offset >= was.length - suffix
        ? offset + now.length - was.length
        : now.length - suffix;
  return { start: at(caret.start), end: at(caret.end) };
}

function looks(left: Look, right: BlockRow): boolean {
  return (
    left.type === right.type &&
    JSON.stringify(left.table) === JSON.stringify(right.table) &&
    JSON.stringify(left.props) === JSON.stringify(opened(right).props)
  );
}

/**
 * One block: its row as last read, and the native input that shows and edits its text. A
 * keystroke is one {@link Blocks.edit} of the content it makes on this device's view of the row,
 * the latest text winning while one is in flight ({@link Title});
 * a row is laid into the input once no keystroke is still to be written, the caret kept on its
 * character.
 */
export class Block {
  readonly look: Signal<Look>;
  readonly title: Title;
  /** The id the block was first read under: its key while its row is refiled. */
  readonly key: string;
  /** The id the block was read under before its last read. */
  #previous: Id<"blocks">;
  #row: BlockRow;
  /** The content the device holds: the row as last read, or what this block last wrote since. */
  #view: Rich;
  #reads = 0;
  #element: HTMLElement | null = null;
  /** The content last laid into the input: a row equal to it is not news. */
  #shown: string | undefined;
  #composing = false;
  /** A row a pending write or a composition kept from the input, the latest laid once it ends. */
  #owed = false;
  /** The body holds back a newer row: the input is not laid over until the next read. */
  #outdated = false;

  constructor(
    private readonly holder: Holder,
    row: BlockRow,
    blocks: Blocks,
  ) {
    const shown = opened(row);
    this.#row = row;
    this.#view = shown.content;
    this.key = row._id;
    this.#previous = row._id;
    this.look = new Signal<Look>({ type: row.type, props: shown.props, table: row.table });
    this.title = new Title(async (edit) => {
      const reads = this.#reads;
      const content = typed(this.#view, edit.base, edit.next);
      await blocks.edit(this.id, content, edit.base, edit.next);
      if (this.#reads === reads) this.#view = content;
      return undefined;
    }, shown.content.text);
  }

  /** The text and marks of the row as last read. */
  get content(): Rich {
    return opened(this.#row).content;
  }

  /** The props of the row as last read. */
  get props(): Props {
    return opened(this.#row).props;
  }

  /** The content the device holds for the block. */
  get view(): Rich {
    return this.#view;
  }

  get id(): Id<"blocks"> {
    return this.#row._id;
  }

  get row(): BlockRow {
    return this.#row;
  }

  /** The id the row was filed under before its last read: its minted id once it is refiled. */
  get minted(): Id<"blocks"> {
    return this.#previous;
  }

  get element(): HTMLElement | null {
    return this.#element;
  }

  /** The text the input shows. */
  get text(): string {
    return this.title.draft;
  }

  /** Where the caret stands in the input, when it is there. */
  get caret(): Caret | undefined {
    return this.#element === null ? undefined : caretOf(this.#element);
  }

  readonly attach = (element: HTMLElement | null): void => {
    if (element === this.#element) return;
    this.#element = element;
    if (element === null) return;
    const { content } = this;
    const pending = this.title.pending || this.title.draft !== content.text;
    this.#shown = pending ? undefined : JSON.stringify(content);
    lay(element, pending ? { text: this.title.draft, marks: [] } : content);
    this.holder.attached(this);
  };

  read(row: BlockRow): void {
    if (row === this.#row && !this.#outdated) return;
    this.#outdated = false;
    if (row !== this.#row) {
      this.#previous = this.#row._id;
      this.#row = row;
      this.#view = this.content;
      this.#reads++;
      if (!looks(this.look.get(), row))
        this.look.write({ type: row.type, props: this.props, table: row.table });
    }
    this.#relay();
  }

  outdated(): void {
    this.#outdated = true;
  }

  /** The input changed: its text is written as the block's next edit, and returned. */
  input(): string {
    const element = this.#element;
    if (element === null) return this.title.draft;
    const text = textOf(element);
    if (text === "" && element.firstChild !== null) element.replaceChildren();
    if (text === this.title.draft || this.#composing) return text;
    this.type(text);
    return text;
  }

  /** Writes `text` as what the input shows. */
  type(text: string): void {
    const started = !this.title.pending;
    const written = this.title.type(text);
    if (!started) return;
    this.holder.writing(this, true);
    written.then(
      () => {
        this.holder.writing(this, false);
        if (this.#owed) this.#relay();
      },
      (error: unknown) => {
        this.holder.writing(this, false);
        this.holder.failed(error);
        this.#owed = false;
      },
    );
  }

  /** Lays `text` into the input with the caret at `caret`, written as the block's next edit. */
  show(text: string, caret: Caret): void {
    const element = this.#element;
    if (element === null) return;
    lay(element, { text, marks: [] });
    this.#shown = undefined;
    place(element, caret);
    this.type(text);
  }

  /** An IME composition began or ended: the input is not laid over while it runs. */
  compose(composing: boolean): void {
    this.#composing = composing;
    if (composing) return;
    this.input();
    if (this.#owed) this.#relay();
  }

  /** Puts the caret at `caret`, focusing the input. */
  focus(caret: Caret): void {
    const element = this.#element;
    if (element === null) return;
    if (document.activeElement !== element) element.focus({ preventScroll: true });
    place(element, caret);
    element.scrollIntoView({ block: "nearest" });
  }

  /**
   * The row shown as it arrives, unless the input holds a keystroke not yet handed to its writer,
   * or one still being written, or a composition runs: the row may answer a state before that
   * write. Once the last write resolves the latest row answers at or after it
   * (`docs/spec/mutations/settlement.yaml, Answered`), so it is laid then, or once the composition
   * ends. After a failed write the typed text stays in the input, as in {@link Title}, until it is
   * written again.
   */
  #relay(): void {
    const element = this.#element;
    if (element !== null && textOf(element) !== this.title.draft) return;
    const { content } = this;
    if (this.title.pending || this.title.failed || this.#composing || this.#outdated) {
      this.#owed = true;
      return;
    }
    this.#owed = false;
    this.title.read(content.text);
    if (element === null) return;
    const shown = JSON.stringify(content);
    if (shown === this.#shown && textOf(element) === content.text) return;
    this.#shown = shown;
    const was = textOf(element);
    const caret = document.activeElement === element ? caretOf(element) : undefined;
    lay(element, content);
    if (caret !== undefined) place(element, mapped(was, content.text, caret));
  }
}
