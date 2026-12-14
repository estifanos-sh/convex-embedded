import type { Id } from "~convex/_generated/dataModel";

import type { Blocks } from "../../../lib/blocks";
import type { Holder, Shown } from "../../../lib/editor";
import type { Props } from "../../../lib/kinds";
import type { Row } from "../../../lib/opener";
import type { Rich } from "../../../lib/rich";
import { Signal } from "../../../lib/signal";
import { Title } from "../../../lib/title";
import { caretOf, lay, place, textOf, type Caret } from "../editor/text";

/** What a block's chrome renders: its type, props and table, one object while they are unchanged. */
export type Look = {
  readonly type: string;
  readonly props: Props;
  readonly table: unknown;
};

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

function looks(left: Look, right: Row): boolean {
  return (
    left.type === right.type &&
    JSON.stringify(left.table) === JSON.stringify(right.table) &&
    JSON.stringify(left.props) === JSON.stringify(right.props)
  );
}

/**
 * One block: its row as last read, and the native input that shows and edits its text. A
 * keystroke is one {@link Blocks.type} of the block's key, called as it is typed ({@link Title});
 * a row is laid into the input once no keystroke is still to resolve, the caret kept on its
 * character.
 */
export class Block implements Shown {
  readonly look: Signal<Look>;
  readonly writer: Title;
  #row: Row;
  #element: HTMLElement | null = null;
  /** The content last laid into the input: a row equal to it is not news. */
  #shown: string | undefined;
  #composing = false;
  /** A row a pending write or a composition kept from the input, the latest laid once it ends. */
  #owed = false;

  constructor(
    private readonly holder: Holder<Block>,
    row: Row,
    blocks: Blocks,
  ) {
    this.#row = row;
    this.look = new Signal<Look>({ type: row.type, props: row.props, table: row.table });
    this.writer = new Title(
      (edit) => blocks.type(this.key, edit.base, edit.next),
      row.content.text,
    );
  }

  /** The text and marks the input shows: the row's, or the draft alone while a keystroke is ahead of it. */
  get rich(): Rich {
    const { content } = this.#row;
    return content.text === this.writer.draft ? content : { text: this.writer.draft, marks: [] };
  }

  get id(): Id<"blocks"> {
    return this.#row._id;
  }

  /** The key the block is made under, the same from its optimistic row to the row its run lands. */
  get key(): string {
    return this.#row.key;
  }

  get row(): Row {
    return this.#row;
  }

  get element(): HTMLElement | null {
    return this.#element;
  }

  /** The text the input shows. */
  get text(): string {
    return this.writer.draft;
  }

  /** Where the caret stands in the input, when it is there. */
  get caret(): Caret | undefined {
    return this.#element === null ? undefined : caretOf(this.#element);
  }

  readonly attach = (element: HTMLElement | null): void => {
    if (element === this.#element) return;
    this.#element = element;
    if (element === null) return;
    const { content } = this.#row;
    const pending = this.writer.pending || this.writer.draft !== content.text;
    this.#shown = pending ? undefined : JSON.stringify(content);
    lay(element, pending ? { text: this.writer.draft, marks: [] } : content);
    this.holder.attached(this);
  };

  read(row: Row): void {
    if (row === this.#row) return;
    this.#row = row;
    if (!looks(this.look.get(), row))
      this.look.write({ type: row.type, props: row.props, table: row.table });
    this.#relay();
  }

  /** The input changed: its text is written as the block's next edit, and returned. */
  input(): string {
    const element = this.#element;
    if (element === null) return this.writer.draft;
    const text = textOf(element);
    if (text === "" && element.firstChild !== null) element.replaceChildren();
    if (text === this.writer.draft || this.#composing) return text;
    this.type(text);
    return text;
  }

  /** Writes `text` as what the input shows. */
  type(text: string): void {
    const write = this.writer.type(text);
    this.holder.written(this, write);
    write.then(
      () => {
        if (!this.writer.pending && this.#owed) this.#relay();
      },
      () => {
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
    if (element !== null && textOf(element) !== this.writer.draft) return;
    const { content } = this.#row;
    if (this.writer.pending || this.writer.failed || this.#composing) {
      this.#owed = true;
      return;
    }
    this.#owed = false;
    this.writer.read(content.text);
    if (element === null) return;
    const shown = JSON.stringify(content);
    if (shown === this.#shown && textOf(element) === content.text) return;
    this.#shown = shown;
    // A settled keystroke answers what the input already shows: laying it again would replace the
    // nodes under the caret and reset the selection.
    const laid = document.createElement(element.tagName);
    lay(laid, content);
    if (laid.innerHTML === element.innerHTML) return;
    const was = textOf(element);
    const caret = document.activeElement === element ? caretOf(element) : undefined;
    lay(element, content);
    if (caret !== undefined) place(element, mapped(was, content.text, caret));
  }
}
