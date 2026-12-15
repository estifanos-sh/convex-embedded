import type { Blocks } from "../../../lib/blocks.ts";
import type { BlockId, Caret, Holder, Shown } from "../../../lib/editor.ts";
import type { Row } from "../../../lib/opener.ts";
import { typed, type Rich } from "../../../lib/rich.ts";
import { Signal } from "../../../lib/signal.ts";
import { Title } from "../../../lib/title.ts";

/** What a block's line renders: its row as last read, and its text and marks with what was typed. */
export type Look = { readonly row: Row; readonly rich: Rich };

/** The body a block reports to, which holds the terminal's one caret. */
export interface Place extends Holder<Block> {
  /** Where the caret stands in `block`, when it is there. */
  caretIn(block: Block): Caret | undefined;
  /** The caret at `caret` of `block`. */
  place(block: Block, caret: Caret): void;
  /** `block`'s text changed from `was` under a read: a caret in it moves with the change. */
  moved(block: Block, was: string): void;
}

/**
 * One block as the terminal shows it. A keystroke is one {@link Blocks.type} of the block's key,
 * called as it is typed ({@link Title}); a row is shown once no keystroke is still to resolve.
 */
export class Block implements Shown {
  readonly writer: Title;
  readonly look: Signal<Look>;

  constructor(
    private readonly holder: Place,
    row: Row,
    blocks: Blocks,
  ) {
    this.look = new Signal<Look>({ row, rich: row.content });
    this.writer = new Title(
      ({ base, next }) => blocks.type(this.key, base, next),
      row.content.text,
    );
  }

  get row(): Row {
    return this.look.get().row;
  }

  get id(): BlockId {
    return this.row._id;
  }

  /** The key the block is made under, the same from its optimistic row to the row its run lands. */
  get key(): string {
    return this.row.key;
  }

  get rich(): Rich {
    return this.look.get().rich;
  }

  get text(): string {
    return this.rich.text;
  }

  get caret(): Caret | undefined {
    return this.holder.caretIn(this);
  }

  /**
   * A read of the block. Its text shows once no keystroke is still to resolve: a read that arrived
   * while one was pending can predate it, and once the last resolves the next read answers at or
   * after it (docs/spec/mutations/settlement.yaml, Answered).
   */
  read(row: Row): void {
    const look = this.look.get();
    if (row === look.row) return;
    this.#show(row);
  }

  type(next: string): void {
    const look = this.look.get();
    this.look.write({ ...look, rich: typed(look.rich, look.rich.text, next) });
    const write = this.writer.type(next);
    this.holder.written(this, write);
    void write.then(
      () => {
        if (!this.writer.pending) this.#show(this.row);
      },
      () => undefined,
    );
  }

  show(text: string, caret: Caret): void {
    this.type(text);
    this.holder.place(this, caret);
  }

  #show(row: Row): void {
    const look = this.look.get();
    this.writer.read(row.content.text);
    const rich = this.writer.pending || this.writer.failed ? look.rich : row.content;
    if (row === look.row && rich === look.rich) return;
    this.look.write({ row, rich });
    if (rich.text !== look.rich.text) this.holder.moved(this, look.rich.text);
  }
}
