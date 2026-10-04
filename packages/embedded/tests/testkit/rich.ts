import * as hegel from "@hegeldev/hegel";
import * as gs from "@hegeldev/hegel/generators";
import type { Value } from "convex/values";

const word = gs
  .arrays(gs.sampledFrom(["a", "b", " ", "é", "😀"]), { maxSize: 8 })
  .map((scalars: string[]) => scalars.join(""));

export type Mark = { from: number; to: number; key: string; value: Value };
export type Rich = { text: string; marks: Mark[] };

/** Marks as the projection spells them: each key's runs of one value, by `from` then `key`. */
export function canonicalMarks({ text, marks }: Rich): Rich {
  const length = Array.from(text).length;
  const keys = [...new Set(marks.map(({ key }) => key))].toSorted();
  const runs: Mark[] = [];
  for (const key of keys) {
    const at: (string | undefined)[] = Array.from({ length }, () => undefined);
    for (const mark of marks)
      if (mark.key === key)
        for (let index = mark.from; index < mark.to; index += 1)
          at[index] = JSON.stringify(mark.value);
    for (let index = 0; index < length; index += 1) {
      const value = at[index];
      if (value === undefined) continue;
      const open = runs.at(-1);
      if (
        open !== undefined &&
        open.key === key &&
        open.to === index &&
        JSON.stringify(open.value) === value
      )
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

/** A rich text edited as an editor edits one: its characters spliced, a mark set or cleared. */
export function drawRich(tc: hegel.TestCase, held: Rich | undefined): Rich {
  const base = held ?? { text: "", marks: [] };
  const scalars = Array.from(base.text);
  const index = tc.draw(gs.integers({ minValue: 0, maxValue: scalars.length }));
  const remove = tc.draw(gs.integers({ minValue: 0, maxValue: scalars.length - index }));
  const inserted = Array.from(tc.draw(word));
  const text = scalars.toSpliced(index, remove, ...inserted).join("");
  const shift = inserted.length - remove;
  // The marks the characters kept carry, moved with them; a removed character's marks go.
  const keep = (at: number) => (at <= index ? at : at >= index + remove ? at + shift : index);
  const marks = base.marks.flatMap((mark) => {
    const from = keep(mark.from);
    const to = keep(mark.to);
    return from < to ? [{ ...mark, from, to }] : [];
  });
  const length = Array.from(text).length;
  if (length === 0 || !tc.draw(gs.booleans())) return canonicalMarks({ text, marks });
  const from = tc.draw(gs.integers({ minValue: 0, maxValue: length - 1 }));
  const to = tc.draw(gs.integers({ minValue: from + 1, maxValue: length }));
  const key = tc.draw(gs.sampledFrom(["bold", "link"]));
  if (tc.draw(gs.booleans())) {
    marks.push({ from, to, key, value: key === "bold" ? true : tc.draw(word) });
    return canonicalMarks({ text, marks });
  }
  return canonicalMarks({
    text,
    marks: marks.flatMap((mark) =>
      mark.key !== key || mark.to <= from || mark.from >= to
        ? [mark]
        : [
            ...(mark.from < from ? [{ ...mark, to: from }] : []),
            ...(mark.to > to ? [{ ...mark, from: to }] : []),
          ],
    ),
  });
}
