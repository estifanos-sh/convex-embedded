import type { Value } from "convex/values";

import { placed } from "./title.ts";

/** A mark over the scalars `from` to `to` of a block's text, keyed as BlockNote keys its styles. */
export type Mark = { from: number; to: number; key: string; value: Value };

/** A value a person sets a mark to, or `null` to clear it: the plain kinds `blocks:mark` takes. */
export type MarkValue = boolean | string | number | null;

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

/** Whether `key` is set over every UTF-16 unit from `start` to `end` of `content`. */
export function covered(content: Rich, key: string, start: number, end: number): boolean {
  if (end <= start) return false;
  const { text, marks } = content;
  const units = new Uint8Array(end - start);
  for (const mark of marks) {
    if (mark.key !== key || mark.value === null || mark.value === false) continue;
    const from = Math.max(utf16(text, mark.from), start);
    const to = Math.min(utf16(text, mark.to), end);
    for (let at = from; at < to; at++) units[at - start] = 1;
  }
  return units.every((value) => value === 1);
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
 * The fields that write `content` to a block that last saw the text `seen` holds, its stamp in
 * both places (`convex/schema.ts`), so no writer changes a block's text without moving the token
 * that `seen` compares.
 */
export function rewritten(seen: { stamp?: number }, content: Rich) {
  const token = stamp(content);
  return { content, stamp: token, seen: { ...seen, stamp: token } };
}

/** The span of `from` that `to` replaces, and what replaces it. */
function splice(from: string, to: string): { start: number; end: number; inserted: string } {
  let start = 0;
  while (start < from.length && start < to.length && from[start] === to[start]) start++;
  let tail = 0;
  while (
    tail + start < from.length &&
    tail + start < to.length &&
    from[from.length - tail - 1] === to[to.length - tail - 1]
  )
    tail++;
  return { start, end: from.length - tail, inserted: to.slice(start, to.length - tail) };
}

/**
 * The text a keystroke makes of `text` when the input reported `next` over `reported`, the text it
 * last reported, rather than over `text`: a native field (React Native's on Android) refuses a text the app gives it while it
 * holds keystrokes the app has not read, so a keystroke typed in a burst after a rewrite (a
 * shortcut's prefix dropped, a slash command's query taken out) is laid onto the rewritten text.
 * Undefined when `next` is the smaller change from `text`.
 */
export function rebased(
  text: string,
  reported: string,
  next: string,
): { text: string; caret: number } | undefined {
  if (reported === text) return undefined;
  const ours = splice(text, next);
  const theirs = splice(reported, next);
  if (
    theirs.end - theirs.start + theirs.inserted.length >=
    ours.end - ours.start + ours.inserted.length
  )
    return undefined;
  const start = mapped(text, reported, theirs.start);
  const end = Math.max(start, mapped(text, reported, theirs.end));
  return {
    text: text.slice(0, start) + theirs.inserted + text.slice(end),
    caret: start + theirs.inserted.length,
  };
}
