import type { Block, PartialBlock } from "@blocknote/core";

import type { BlockWrite } from "../../../../app/convex/documents";

export type Mark = { from: number; to: number; key: string; value: unknown };
export type Rich = { text: string; marks: Mark[] };

/** A block row as the body's paginated query returns it. */
export type BlockRow = {
  _id: string;
  type: string;
  props: Record<string, unknown>;
  content: Rich;
  table?: unknown;
  children: { blocks?: string[] };
};

type Inline = Extract<NonNullable<Block["content"]>, readonly unknown[]>;
type Styled = { type: "text"; text: string; styles: Record<string, unknown> };

/**
 * A block's inline content as a rich text: its characters, and a mark per style over each run,
 * a link as the `link` mark carrying its address.
 */
export function richOf(content: Block["content"]): Rich {
  let text = "";
  const marks: Mark[] = [];
  const styled = (run: Styled, link?: string) => {
    const from = Array.from(text).length;
    text += run.text;
    const to = Array.from(text).length;
    if (from === to) return;
    for (const [key, value] of Object.entries(run.styles)) marks.push({ from, to, key, value });
    if (link !== undefined) marks.push({ from, to, key: "link", value: link });
  };
  if (!Array.isArray(content)) return { text, marks };
  for (const item of content as Inline) {
    if (item.type === "text") styled(item as Styled);
    else if (item.type === "link")
      for (const run of (item as { href: string; content: Styled[] }).content)
        styled(run, (item as { href: string }).href);
  }
  return { text, marks };
}

/** A rich text as BlockNote's inline content: a run per span of equal marks, a link per address. */
export function inlineOf(rich: Rich): PartialBlock["content"] {
  const scalars = Array.from(rich.text);
  const at = scalars.map(() => new Map<string, unknown>());
  for (const { from, to, key, value } of rich.marks)
    for (let index = from; index < to && index < at.length; index += 1) at[index]?.set(key, value);
  const spelled = (marks: Map<string, unknown> | undefined) =>
    JSON.stringify(
      [...(marks ?? new Map()).entries()].toSorted(([left], [right]) => (left < right ? -1 : 1)),
    );
  const runs: { text: string; marks: Map<string, unknown> }[] = [];
  for (const [index, scalar] of scalars.entries()) {
    const marks = at[index] ?? new Map<string, unknown>();
    const open = runs.at(-1);
    if (open !== undefined && spelled(open.marks) === spelled(marks)) open.text += scalar;
    else runs.push({ text: scalar, marks });
  }
  const content: unknown[] = [];
  for (const { text, marks } of runs) {
    const styles = Object.fromEntries([...marks].filter(([key]) => key !== "link"));
    const run = { type: "text", text, styles };
    const link = marks.get("link");
    const open = content.at(-1) as { type: string; href?: string; content?: unknown[] } | undefined;
    if (typeof link !== "string") content.push(run);
    else if (open?.type === "link" && open.href === link) open.content?.push(run);
    else content.push({ type: "link", href: link, content: [run] });
  }
  return content as PartialBlock["content"];
}

/**
 * The editor's blocks as the body writes them: each its row's id when it names one and the
 * editor's own key, with its rich text, or its table as a plain value.
 */
export function writesOf(
  blocks: readonly Block[],
  row: (id: string) => string | undefined,
): BlockWrite[] {
  return blocks.map((block) => {
    const table =
      Array.isArray(block.content) || block.content === undefined ? undefined : block.content;
    const id = row(block.id);
    return {
      ...(id === undefined ? {} : { id }),
      key: block.id,
      type: block.type,
      props: { ...block.props },
      content: table === undefined ? canonical(richOf(block.content)) : { text: "", marks: [] },
      ...(table === undefined ? {} : { table }),
      children: writesOf(block.children, row),
    } as BlockWrite;
  });
}

/** Every block's id, parents before children. */
export function idsOf(blocks: readonly Block[]): string[] {
  return blocks.flatMap((block) => [block.id, ...idsOf(block.children)]);
}

/**
 * The document the rows spell, in the order the document and each block hold their children:
 * a row no order names yet (its insert landed before the order that places it) is left out.
 */
export function blocksOf(
  order: readonly string[],
  rows: ReadonlyMap<string, BlockRow>,
): PartialBlock[] {
  const seen = new Set<string>();
  const build = (ids: readonly string[]): PartialBlock[] =>
    ids.flatMap((id) => {
      const row = rows.get(id);
      if (row === undefined || seen.has(id)) return [];
      seen.add(id);
      return [
        {
          id,
          type: row.type,
          props: row.props,
          content: row.table === undefined ? inlineOf(row.content) : row.table,
          children: build(row.children.blocks ?? []),
        } as PartialBlock,
      ];
    });
  return build(order);
}

/** The rows spelled as the editor writes them: what the body compares the editor against. */
export function writesOfRows(
  order: readonly string[],
  rows: ReadonlyMap<string, BlockRow>,
): BlockWrite[] {
  const seen = new Set<string>();
  const build = (ids: readonly string[]): BlockWrite[] =>
    ids.flatMap((id) => {
      const row = rows.get(id);
      if (row === undefined || seen.has(id)) return [];
      seen.add(id);
      return [
        {
          id,
          // A block the editor shows from a row carries the row's id as its own.
          key: id,
          type: row.type,
          props: { ...row.props },
          content: canonical(row.content),
          ...(row.table === undefined ? {} : { table: row.table }),
          children: build(row.children.blocks ?? []),
        } as BlockWrite,
      ];
    });
  return build(order);
}

/** Marks as the engine renders them: each key's runs of one value, by `from` then `key`. */
export function canonical({ text, marks }: Rich): Rich {
  const length = Array.from(text).length;
  const keys = [...new Set(marks.map(({ key }) => key))].toSorted();
  const runs: Mark[] = [];
  for (const key of keys) {
    const at: (string | undefined)[] = Array.from({ length }, () => undefined);
    for (const mark of marks)
      if (mark.key === key)
        for (let index = mark.from; index < mark.to && index < length; index += 1)
          at[index] = JSON.stringify(mark.value);
    for (let index = 0; index < length; index += 1) {
      const value = at[index];
      if (value === undefined) continue;
      const open = runs.at(-1);
      if (open?.key === key && open.to === index && JSON.stringify(open.value) === value)
        open.to = index + 1;
      else runs.push({ from: index, to: index + 1, key, value: JSON.parse(value) });
    }
  }
  return {
    text,
    marks: runs.toSorted((left, right) =>
      left.from !== right.from ? left.from - right.from : left.key < right.key ? -1 : 1,
    ),
  };
}
