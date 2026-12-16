import type { ConvexEmbeddedClient } from "@estifanos-sh/convex-embedded/bun";

import type { Id } from "../../../convex/_generated/dataModel.ts";
import { Blocks } from "../../../lib/blocks.ts";
import { Editor, type Caret } from "../../../lib/editor.ts";
import type { Failures } from "../../../lib/failure.ts";
import { paragraph } from "../../../lib/kinds.ts";
import type { Row } from "../../../lib/opener.ts";
import { mapped } from "../../../lib/rich.ts";
import { Signal } from "../../../lib/signal.ts";
import { PageTitle } from "../../../lib/titles.ts";
import { Block, type Place } from "./block.ts";

/** Where the terminal's one caret stands: in the title, or in the block keyed `key`. */
export type Spot =
  | { readonly kind: "title"; readonly at: number }
  | { readonly kind: "block"; readonly key: string; readonly at: number };

/**
 * A page's body in the terminal: the shared {@link Editor} over blocks each drawn as a line, and the
 * title's writer. The caret is this body's, by block key, so every key reaches the block it
 * names whatever the screen last drew.
 */
export class Body extends Editor<Block> implements Place {
  readonly caret = new Signal<Spot>({ kind: "title", at: 0 });
  readonly title: PageTitle;
  /** The title text the caret was last placed in, which a read's change maps it across. */
  #drawn = "";
  readonly #stops: (() => void)[] = [];

  constructor(
    client: ConvexEmbeddedClient,
    readonly space: Id<"spaces">,
    page: Id<"pages">,
    failures: Failures,
  ) {
    super(client, new Blocks(client, space, page), page, failures);
    this.title = new PageTitle(client, space, page);
  }

  open(): void {
    super.open();
    this.#stops.push(this.title.follow());
    // follow() reads at once: the caret maps from the title as it then stands.
    this.#drawn = this.title.draft;
    this.#stops.push(this.title.subscribe(() => this.#titled()));
  }

  close(): void {
    for (const stop of this.#stops.splice(0)) stop();
    super.close();
  }

  protected make(row: Row): Block {
    return new Block(this, row, this.blocks);
  }

  protected reach(block: Block, caret: Caret): boolean {
    this.place(block, caret);
    return true;
  }

  caretIn(block: Block): Caret | undefined {
    const spot = this.caret.get();
    return spot.kind === "block" && spot.key === block.key
      ? { start: spot.at, end: spot.at }
      : undefined;
  }

  place(block: Block, caret: Caret): void {
    this.caret.write({ kind: "block", key: block.key, at: caret.start });
  }

  moved(block: Block, was: string): void {
    const spot = this.caret.get();
    if (spot.kind === "block" && spot.key === block.key)
      this.caret.write({ ...spot, at: mapped(block.text, was, spot.at) });
  }

  /** The caret in the title at `at`. */
  lift(at: number): void {
    this.caret.write({ kind: "title", at });
  }

  /** A keystroke in the title: it now shows `next`, the caret at `at`. */
  retitle(next: string, at: number): void {
    this.#drawn = next;
    this.lift(at);
    void this.run(() => this.title.type(next));
  }

  /** The title's draft changed: a read's change moves a caret in the title with it. */
  #titled(): void {
    const was = this.#drawn;
    this.#drawn = this.title.draft;
    const spot = this.caret.get();
    if (spot.kind === "title" && this.#drawn !== was) this.lift(mapped(this.#drawn, was, spot.at));
  }

  /**
   * Return at `at` in the title: the title keeps its text before it, and the line it opens takes
   * the rest. An empty head, the page's first top-level block when a paragraph, takes that line as
   * a keystroke; any other head stays under a new paragraph.
   */
  descend(at: number): void {
    const text = this.title.draft;
    const tail = text.slice(at);
    this.#drawn = text.slice(0, at);
    if (tail !== "") void this.run(() => this.title.type(this.#drawn));
    const head = this.head.get();
    if (head !== undefined && head.text === "") {
      if (tail !== "") head.type(tail);
      this.place(head, { start: 0, end: 0 });
      return;
    }
    const key = crypto.randomUUID();
    void this.run(async () => {
      const made = this.blocks.insert(
        { parent: null, after: null },
        key,
        "paragraph",
        paragraph,
        tail,
      );
      this.aim(key, { start: 0, end: 0 });
      await made;
    });
  }

  /** Backspace at the start of the first block: the caret goes up to the title, an empty block with it. */
  rise(block: Block): void {
    if (block.text === "" && this.entries.get().length > 1)
      void this.run(() => this.blocks.remove([block.key]));
    this.lift(this.title.draft.length);
  }
}
