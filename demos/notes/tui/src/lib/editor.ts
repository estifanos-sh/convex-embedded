import type { ConvexEmbeddedClient } from "@estifanos-sh/convex-embedded/bun";
import type { FunctionReturnType } from "convex/server";

import { api } from "../../../convex/_generated/api.ts";
import type { Id } from "../../../convex/_generated/dataModel.ts";
import { cut, joined, stripped } from "../../../convex/lib/blocks.ts";
import { defaults, lists, paragraph, turned, type Props } from "../../../lib/kinds.ts";
import { mapped, typed } from "../../../lib/rich.ts";
import { Signal } from "../../../lib/signal.ts";
import { Title } from "../../../lib/title.ts";
import { body } from "../../../lib/workspace.ts";
import { shown, Written, type Plain, type Sealed } from "../../../lib/written.ts";

/** A block's row as `pages:blocks` answers it, a private block's `sealed` opened. */
export type BlockRow = FunctionReturnType<typeof api.pages.blocks>["page"][number];

/** Where typing lands: the page's title, or one of its blocks, at a UTF-16 offset of its text. */
export type Caret =
  | { readonly kind: "title"; readonly at: number }
  | { readonly kind: "block"; readonly id: Id<"blocks">; readonly at: number };

/** A row's text and props as the editor shows them: a shared block's own, a private one's opened. */
function opened(row: BlockRow): Plain {
  return body(row);
}

const TITLE = "title";

/**
 * One open page's editing: a keystroke writer per line ({@link Title}, the title's and each
 * block's), the caret, and the structural writes (split, merge, indent, convert). A shared space's
 * keystroke is `blocks:type` of the edit from the text the line showed, which the engine merges
 * with every concurrent edit; a private space's block is computed here over its plaintext and
 * written whole through `blocks:sealedWrite`, each write held from its call ({@link Written}).
 * A read that lands while the caret's line changed under it moves the caret with the change.
 */
export class Editor {
  readonly caret = new Signal<Caret>({ kind: "title", at: 0 });
  readonly #lines = new Map<string, Title>();
  readonly #rows = new Map<string, BlockRow>();
  readonly #written = new Written();

  constructor(
    private readonly client: ConvexEmbeddedClient,
    readonly space: Id<"spaces">,
    readonly page: Id<"pages">,
    readonly sealed: boolean,
  ) {}

  /** The title's writer. */
  title(text: string): Title {
    return this.#line(TITLE, text, ({ base, next }) =>
      this.sealed
        ? this.client.mutation(api.pages.sealTitle, {
            space: this.space,
            id: this.page,
            sealed: next,
          })
        : this.client.mutation(api.pages.editTitle, {
            id: this.page,
            title: next,
            ...(base === undefined ? {} : { base }),
          }),
    );
  }

  /** `row`'s writer. */
  block(row: BlockRow): Title {
    const id = row._id;
    this.#rows.set(id, row);
    return this.#line(id, opened(row).content.text, ({ base, next }) => {
      if (!this.sealed)
        return this.client.mutation(api.blocks.type, {
          id,
          text: next,
          ...(base === undefined ? {} : { base }),
        });
      const now = this.#held(id);
      return this.#seal(id, {
        type: now.type,
        value: { ...now.value, content: typed(now.value.content, base, next) },
      });
    });
  }

  /** A read of a line's text: the draft takes it once no write is in flight, and the caret moves with it. */
  read(key: string, text: string, row?: BlockRow): void {
    if (row !== undefined) this.#rows.set(key, row);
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
    const next = { type, props: defaults(type) };
    let created: Id<"blocks">;
    if (this.sealed) {
      const { type: kept, value } = this.#value(row._id);
      const { head, tail } = cut(value.content, at, draft);
      created = await this.#written.write(
        row._id,
        { type: kept, value: { ...value, content: head } },
        this.client.mutation(api.blocks.sealedSplit, {
          space: this.space,
          id: row._id,
          type,
          head: { ...value, content: head },
          tail: { content: tail, props: next.props },
        }),
      );
    } else
      created = await this.client.mutation(api.blocks.split, {
        id: row._id,
        at,
        next,
        base: draft,
      });
    this.caret.write({ kind: "block", id: created, at: 0 });
  }

  /** Backspace at `row`'s start, after `into`: their texts join in `into`, the caret between them. */
  async merge(row: BlockRow, into: BlockRow): Promise<void> {
    const at = this.#draft(into._id).length;
    if (this.sealed) {
      const content = this.#value(row._id).value.content;
      const target = this.#value(into._id);
      const joins: Sealed = {
        type: target.type,
        value: { ...target.value, content: joined(target.value.content, content) },
      };
      await this.#written.write(
        into._id,
        joins,
        this.client.mutation(api.blocks.sealedMerge, {
          space: this.space,
          id: row._id,
          into: into._id,
          sealed: joins.value,
        }),
      );
    } else await this.client.mutation(api.blocks.merge, { id: row._id, into: into._id });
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
    await this.client.mutation(api.blocks.indent, { id: row._id });
  }

  async outdent(row: BlockRow): Promise<void> {
    await this.client.mutation(api.blocks.outdent, { id: row._id });
  }

  async remove(row: BlockRow): Promise<void> {
    await this.client.mutation(api.blocks.remove, { ids: [row._id] });
  }

  /** A paragraph after `after` (first when `null`), the caret in it. */
  async insert(after: Id<"blocks"> | null): Promise<void> {
    const place = { space: this.space, page: this.page, parent: null, after, type: "paragraph" };
    const created = this.sealed
      ? await this.client.mutation(api.blocks.insert, {
          ...place,
          props: {},
          text: "",
          sealed: { content: { text: "", marks: [] }, props: paragraph },
        })
      : await this.client.mutation(api.blocks.insert, { ...place, props: paragraph, text: "" });
    this.caret.write({ kind: "block", id: created, at: 0 });
  }

  async #set(row: BlockRow, type: string, props: Props, strip: string): Promise<void> {
    if (!this.sealed) {
      await (strip === ""
        ? this.client.mutation(api.blocks.set, { id: row._id, type, props })
        : this.client.mutation(api.blocks.convert, { id: row._id, type, props, strip }));
      return;
    }
    const { content } = this.#value(row._id).value;
    await this.#seal(row._id, {
      type,
      value: { content: stripped(content, strip) ?? content, props },
    });
  }

  #seal(id: Id<"blocks">, sealed: Sealed): Promise<null> {
    return this.#written.write(
      id,
      sealed,
      this.client.mutation(api.blocks.sealedWrite, {
        space: this.space,
        id,
        type: sealed.type,
        sealed: sealed.value,
      }),
    );
  }

  /** A private block's type and value as this device last wrote or read it. */
  #held(id: Id<"blocks">): Sealed {
    const row = this.#rows.get(id);
    const read: Sealed =
      row === undefined
        ? { type: "paragraph", value: { content: { text: "", marks: [] }, props: paragraph } }
        : { type: row.type, value: opened(row) };
    return this.#written.value(id, read);
  }

  /** {@link #held}, its marks laid onto the text the line shows. */
  #value(id: Id<"blocks">): Sealed {
    const now = this.#held(id);
    return {
      type: now.type,
      value: { ...now.value, content: shown(now.value.content, this.#draft(id)) },
    };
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
