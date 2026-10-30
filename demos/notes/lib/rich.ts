import type { Value } from "convex/values";

import { placed } from "./title.ts";

/** A mark over the scalars `from` to `to` of a block's text, keyed as BlockNote keys its styles. */
export type Mark = { from: number; to: number; key: string; value: Value };

/** A block's rich text: offsets in its marks count Unicode scalar values, as the engine's do. */
export type Rich = { text: string; marks: Mark[] };

/**
 * The scalar index of the UTF-16 offset `at` in `text`, which an editor's native input counts in;
 * clamped to the text, an offset inside a surrogate pair taken as the scalar it splits.
 */
export function scalarAt(text: string, at: number): number {
  let units = 0;
  let index = 0;
  for (const scalar of text) {
    units += scalar.length;
    if (units > at) return index;
    index++;
  }
  return index;
}

/** The UTF-16 offset of the scalar `scalar` in `text`, clamped to its end. */
export function utf16(text: string, scalar: number): number {
  let units = 0;
  let index = 0;
  for (const value of text) {
    if (index === scalar) return units;
    units += value.length;
    index++;
  }
  return units;
}

/** The number of scalars in `text`. */
export function scalars(text: string): number {
  return Array.from(text).length;
}

/**
 * The marks after the scalars `from` to `to` became `inserted` scalars: a mark before the window
 * stays, one after it moves with the text, and one the edit lands strictly inside grows over what
 * was typed there; typing at a mark's edge leaves the typed scalars unmarked.
 */
export function shifted(
  marks: readonly Mark[],
  from: number,
  to: number,
  inserted: number,
): Mark[] {
  const shift = inserted - (to - from);
  return marks.flatMap((mark) => {
    if (mark.to <= from) return [mark];
    if (mark.from >= to) return [{ ...mark, from: mark.from + shift, to: mark.to + shift }];
    const end = Math.max(from + inserted, mark.to + shift);
    return end > mark.from ? [{ ...mark, to: end }] : [];
  });
}

/**
 * The rich text after an editor's input changed from `base`, the text it showed, to `next`: the
 * change laid onto `current` where `base` still stands, its marks following the text.
 */
export function typed(current: Rich, base: string | undefined, next: string): Rich {
  const { text, splices } = placed(current.text, base, next);
  let marks = current.marks;
  for (let at = splices.length - 1; at >= 0; at--) {
    const splice = splices[at];
    if (splice !== undefined) marks = shifted(marks, splice.from, splice.to, splice.inserted);
  }
  return { text, marks };
}

/** The marks over the scalars `from` to `to`, counted from `from`. */
export function clipped(marks: readonly Mark[], from: number, to: number): Mark[] {
  return marks.flatMap((mark) => {
    const start = Math.max(mark.from, from);
    const end = Math.min(mark.to, to);
    return end > start ? [{ ...mark, from: start - from, to: end - from }] : [];
  });
}

/** `marks` with `key` set to `value` over the scalars `from` to `to`, or cleared there on `null`. */
export function marked(
  marks: readonly Mark[],
  from: number,
  to: number,
  key: string,
  value: Value,
): Mark[] {
  const kept = marks.flatMap((mark) => {
    if (mark.key !== key || mark.to <= from || mark.from >= to) return [mark];
    return [
      ...(mark.from < from ? [{ ...mark, to: from }] : []),
      ...(mark.to > to ? [{ ...mark, from: to }] : []),
    ];
  });
  return value === null || from >= to ? kept : [...kept, { from, to, key, value }];
}

/**
 * A token of `content` (FNV-1a over its text and marks), the same wherever the same content is
 * computed, so a device's run and the deployment's replay of one write stamp alike.
 */
export function stamp(content: Rich): number {
  const source = content.text + JSON.stringify(content.marks);
  let hash = 0x811c9dc5;
  for (let at = 0; at < source.length; at++) {
    hash ^= source.charCodeAt(at);
    hash = Math.imul(hash, 0x01000193) >>> 0;
  }
  return hash;
}

/**
 * The UTF-16 offset `at` of `base`, the text an editor showed, in `current`, the text as it stands:
 * past the change between them, it moves with it; inside it, it lands at the change's end.
 */
export function mapped(current: string, base: string | undefined, at: number): number {
  if (base === undefined || base === current) return at;
  let prefix = 0;
  while (prefix < base.length && prefix < current.length && base[prefix] === current[prefix])
    prefix++;
  let suffix = 0;
  while (
    suffix + prefix < base.length &&
    suffix + prefix < current.length &&
    base[base.length - suffix - 1] === current[current.length - suffix - 1]
  )
    suffix++;
  if (at <= prefix) return at;
  if (at >= base.length - suffix) return at + current.length - base.length;
  return current.length - suffix;
}

/**
 * The fields that write `content` to a block whose children are `children`, its stamp in both
 * places (`convex/schema.ts`), so no writer changes a block's text without moving the token that
 * `seen` compares.
 */
export function rewritten<Id extends string>(
  children: { blocks?: Id[]; stamp?: number },
  content: Rich,
  blocks: Id[] | undefined = children.blocks,
) {
  const token = stamp(content);
  return {
    content,
    stamp: token,
    children: { ...children, ...(blocks === undefined ? {} : { blocks }), stamp: token },
  };
}
