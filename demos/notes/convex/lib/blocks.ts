import type { Value } from "convex/values";

import {
  clipped,
  mapped,
  rewritten,
  scalarAt,
  scalars,
  typed,
  type Mark,
  type Rich,
} from "../../lib/rich";
import { rebase } from "../../lib/title";

// The text math of the block editor, which `convex/blocks.ts` runs inside `ctx.open`: over a
// private space's sealed text on its member's device, over a shared space's plain text on both
// sides (docs/spec/fields/sealed.yaml, Opened).

/** A shared space's plain text, as its row or argument holds it; `undefined` for an envelope. */
export function plainText(value: unknown): string | undefined {
  return typeof value === "string" ? value : undefined;
}

/** A shared space's plain rich text, as its row holds it; `undefined` for an envelope. */
export function plainRich(value: unknown): Rich | undefined {
  if (value === null || typeof value !== "object" || value instanceof ArrayBuffer) return undefined;
  const text: unknown = Reflect.get(value, "text");
  const held: unknown = Reflect.get(value, "marks");
  if (typeof text !== "string" || !Array.isArray(held)) return undefined;
  const marks: Mark[] = [];
  for (const item of held) {
    const mark = plainMark(item);
    if (mark === undefined) return undefined;
    marks.push(mark);
  }
  return { text, marks };
}

function plainMark(item: unknown): Mark | undefined {
  if (item === null || typeof item !== "object") return undefined;
  const [from, to, key, value]: unknown[] = ["from", "to", "key", "value"].map((name) =>
    Reflect.get(item, name),
  );
  const held = plainValue(value);
  return typeof from === "number" &&
    typeof to === "number" &&
    typeof key === "string" &&
    held !== undefined
    ? { from, to, key, value: held }
    : undefined;
}

/** A shared space's plain mark value, as its row or argument holds it; `undefined` otherwise. */
export function plainValue(value: unknown): Value | undefined {
  return value === null ||
    typeof value === "string" ||
    typeof value === "number" ||
    typeof value === "boolean"
    ? value
    : undefined;
}

/**
 * Enter at the UTF-16 offset `at` of `base`, the text the editor showed: the text before it and
 * the text after it, each with the marks over it.
 */
export function cut(
  content: Rich,
  at: number,
  base: string | undefined,
): { head: Rich; tail: Rich } {
  const { text, marks } = content;
  const point = scalarAt(text, mapped(text, base, at));
  const all = Array.from(text);
  return {
    head: { text: all.slice(0, point).join(""), marks: clipped(marks, 0, point) },
    tail: { text: all.slice(point).join(""), marks: clipped(marks, point, all.length) },
  };
}

/** Backspace at a block's start: `block`'s text and marks after `target`'s. */
export function joined(target: Rich, block: Rich): Rich {
  const offset = scalars(target.text);
  return {
    text: target.text + block.text,
    marks: [
      ...target.marks,
      ...block.marks.map((mark) => ({ ...mark, from: mark.from + offset, to: mark.to + offset })),
    ],
  };
}

/**
 * A markdown shortcut or a slash command's text: `strip`, the prefix typed to ask for it, leaves
 * the start of the text; `undefined` when the text does not start with it.
 */
export function stripped(content: Rich, strip: string): Rich | undefined {
  const { text } = content;
  if (strip === "" || !text.startsWith(strip)) return undefined;
  return typed(content, text, text.slice(strip.length));
}

/**
 * The plain fields that follow a shared block's `content` written as `next`: its stamp in both
 * places (`lib/rich.ts`, `rewritten`), and `text`, the copy the block search index reads, since a
 * search index reads no rich or sealed text (docs/spec/search/text.yaml, Rich). `text` is a
 * collaborative text, so its rendered value is the merged text (docs/spec/fields/log.yaml,
 * Rendered); it takes the change from the content the run read to `next`, laid onto `text` as the
 * run read it, never `next.text` itself: the two are separate fields whose rows merge apart, and a
 * copy of one written over the other would undo another writer's text there. A private block has
 * none: `next` is `undefined`, and a stale write of its text is refused as superseded instead
 * (docs/spec/mutations/admission.yaml, Superseded).
 */
export function copied(
  block: { seen: { stamp?: number }; content: unknown; text: string },
  next: Rich | undefined,
) {
  if (next === undefined) return {};
  const { stamp, seen } = rewritten(block.seen, next);
  return {
    stamp,
    seen,
    text: rebase(block.text, plainRich(block.content)?.text ?? "", next.text),
  };
}
