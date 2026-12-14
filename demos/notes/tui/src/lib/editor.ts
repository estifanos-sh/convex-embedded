import type { ConvexEmbeddedClient } from "@estifanos-sh/convex-embedded/bun";
import type { FunctionReturnType } from "convex/server";

import { api } from "../../../convex/_generated/api.ts";
import type { Id } from "../../../convex/_generated/dataModel.ts";
import { defaults, lists, paragraph, turned, type Props } from "../../../lib/kinds.ts";
import type { Rich } from "../../../lib/rich.ts";
import { mapped } from "../../../lib/rich.ts";
import { Signal } from "../../../lib/signal.ts";
import { Title } from "../../../lib/title.ts";
import { body } from "../../../lib/workspace.ts";

/** A block's row as `pages:blocks` answers it, a private block's text and props opened. */
export type BlockRow = FunctionReturnType<typeof api.pages.blocks>["page"][number];

/** Where typing lands: the page's title, or one of its blocks, at a UTF-16 offset of its text. */
export type Caret =
  | { readonly kind: "title"; readonly at: number }
  | { readonly kind: "block"; readonly id: Id<"blocks">; readonly at: number };

/** A row's text and props as the editor shows them. */
function opened(row: BlockRow): { readonly content: Rich; readonly props: Props } {
  return body(row);
}

const TITLE = "title";

/**
 * One open page's editing: a keystroke writer per line ({@link Title}, the title's and each
 * block's), the caret, and the structural writes (split, merge, indent, convert). A keystroke is
 * `blocks:type` of the edit from the text the line showed, which the engine merges with every
 * concurrent edit in a shared space and computes over the sealed text on this device in a private
 * one. A read that lands while the caret's line changed under it moves the caret with the change.
 */
export class Editor {
  readonly caret = new Signal<Caret>({ kind: "title", at: 0 });
  readonly #lines = new Map<string, Title>();

  constructor(
    private readonly client: ConvexEmbeddedClient,
    readonly space: Id<"spaces">,
    readonly page: Id<"pages">,
  ) {}

  /** The title's writer. */
  title(text: string): Title {
    return this.#line(TITLE, text, ({ base, next }) =>
      this.client.mutation(api.pages.editTitle, {
        space: this.space,
        id: this.page,
        title: next,
        ...(base === undefined ? {} : { base }),
      }),
    );
  }

  /** `row`'s writer. */
  block(row: BlockRow): Title {
    const { key } = row;
    return this.#line(row._id, opened(row).content.text, ({ base, next }) =>
      this.client.mutation(api.blocks.type, {
        space: this.space,
        block: key,
        text: next,
        ...(base === undefined ? {} : { base }),
      }),
    );
  }

  /** A read of a line's text: the draft takes it once no write is in flight, and the caret moves with it. */
  read(key: string, text: string): void {
    const line = this.#lines.get(key);
    if (line === undefined) return;
    const before = line.draft;
    line.read(text);
    const caret = this.caret.get();
    if (line.draft === before || this.#key(caret) !== key) return;
    this.caret.write({ ...caret, at: mapped(line.draft, before, caret.at) });
  }

  /** A keystroke on the caret's line: it now shows `next`, with the caret at `at`. */
  type(next: string, at: number): Promise<void> {
    const caret = this.caret.get();
    const line = this.#lines.get(this.#key(caret));
    this.caret.write({ ...caret, at });
    return line === undefined ? Promise.resolve() : line.type(next);
  }

  /** Enter at `at` in `row`: an empty list item leaves its list, any other block splits there. */
  async split(row: BlockRow, at: number): Promise<void> {
    const draft = this.#draft(row._id);
    if (lists.has(row.type) && draft === "") return await this.turn(row, "paragraph", {});
    const type = lists.has(row.type) ? row.type : "paragraph";
    const created = await this.client.mutation(api.blocks.split, {
      space: this.space,
      block: row.key,
      at,
      key: crypto.randomUUID(),
      type,
      props: defaults(type),
      base: draft,
    });
    this.caret.write({ kind: "block", id: created, at: 0 });
  }

  /** Backspace at `row`'s start, after `into`: their texts join in `into`, the caret between them. */
  async merge(row: BlockRow, into: BlockRow): Promise<void> {
    const at = this.#draft(into._id).length;
    await this.client.mutation(api.blocks.merge, { block: row.key, into: into.key });
    this.caret.write({ kind: "block", id: into._id, at });
  }

  /** `row` becomes a block of `type`, keeping its text and the props every type keeps. */
  turn(row: BlockRow, type: string, props: Props): Promise<void> {
    return this.#set(row, type, turned(opened(row).props, type, props), "");
  }

  /** A markdown shortcut typed at a paragraph's start: it becomes `type`, and `strip` leaves its text. */
  convert(row: BlockRow, type: string, props: Props, strip: string): Promise<void> {
    const caret = this.caret.get();
    if (caret.kind === "block" && caret.id === row._id)
      this.caret.write({ ...caret, at: Math.max(0, caret.at - strip.length) });
    return this.#set(row, type, turned(opened(row).props, type, props), strip);
  }

  /** A to-do's box ticked or cleared. */
  check(row: BlockRow): Promise<void> {
    const props = opened(row).props;
    return this.#set(row, row.type, { ...props, checked: props.checked !== true }, "");
  }

  async indent(row: BlockRow): Promise<void> {
    await this.client.mutation(api.blocks.indent, { block: row.key });
  }

  async outdent(row: BlockRow): Promise<void> {
    await this.client.mutation(api.blocks.outdent, { block: row.key });
  }

  async remove(row: BlockRow): Promise<void> {
    await this.client.mutation(api.blocks.remove, { blocks: [row.key] });
  }

  /** A paragraph after the block keyed `after` (first when `null`), the caret in it. */
  async insert(after: string | null): Promise<void> {
    const created = await this.client.mutation(api.blocks.insert, {
      space: this.space,
      page: this.page,
      parent: null,
      after,
      key: crypto.randomUUID(),
      type: "paragraph",
      props: paragraph,
      text: "",
    });
    this.caret.write({ kind: "block", id: created, at: 0 });
  }

  async #set(row: BlockRow, type: string, props: Props, strip: string): Promise<void> {
    await (strip === ""
      ? this.client.mutation(api.blocks.set, { block: row.key, type, props })
      : this.client.mutation(api.blocks.convert, {
          space: this.space,
          block: row.key,
          type,
          props,
          strip,
        }));
  }

  #draft(key: string): string {
    return this.#lines.get(key)?.draft ?? "";
  }

  #key(caret: Caret): string {
    return caret.kind === "title" ? TITLE : caret.id;
  }

  #line(
    key: string,
    text: string,
    edit: (edit: { base?: string; next: string }) => Promise<unknown>,
  ): Title {
    const held = this.#lines.get(key);
    if (held !== undefined) return held;
    const line = new Title(edit, text);
    this.#lines.set(key, line);
    return line;
  }
}
