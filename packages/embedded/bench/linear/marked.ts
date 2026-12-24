import { type GenericId, type Infer, v } from "convex/values";

/** One mark added to a `kinds` row, by a replicated handler (`kinds:press`) or a plain one
 * (`raw:press`): `note` the id a list of ids takes for it. */
export const MARKED = {
  id: v.id("kinds"),
  kind: v.union(
    v.literal("text"),
    v.literal("rich"),
    v.literal("count"),
    v.literal("set"),
    v.literal("order"),
    v.literal("map"),
    v.literal("list"),
    v.literal("tree"),
  ),
  mark: v.number(),
  note: v.id("notes"),
};

interface Row {
  readonly text: string;
  readonly rich: { text: string; marks: { from: number; to: number; key: string; value: any }[] };
  readonly count: number;
  readonly set: number[];
  readonly order: GenericId<"notes">[];
  readonly map: object;
  readonly nested: { list?: { n: number; v: number }[]; tree?: { v: number }[] };
}

/** The columns `row` takes with `mark` added first in its value of `kind`. */
export const marked = (
  row: Row,
  { kind, mark, note }: { kind: Infer<typeof MARKED.kind>; mark: number; note: GenericId<"notes"> },
) => {
  const letter = String.fromCodePoint(97 + mark);
  switch (kind) {
    case "text":
      return { text: `${letter}${row.text}` };
    case "rich":
      return { rich: { ...row.rich, text: `${letter}${row.rich.text}` } };
    case "count":
      return { count: row.count + 10 ** mark };
    case "set":
      return { set: [...row.set, mark] };
    case "order":
      return { order: [note, ...row.order] };
    case "map":
      return { map: { ...row.map, [letter]: mark } };
    case "list":
      return { nested: { ...row.nested, list: [{ n: mark, v: 0 }, ...(row.nested.list ?? [])] } };
    case "tree":
      return { nested: { ...row.nested, tree: [{ v: mark }, ...(row.nested.tree ?? [])] } };
  }
};
