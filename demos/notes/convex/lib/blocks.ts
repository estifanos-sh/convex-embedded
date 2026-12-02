import { clipped, mapped, rewritten, scalarAt, scalars, typed, type Rich } from "../../lib/rich";

// The text math of the block editor, one implementation: `convex/blocks.ts` runs it on a shared
// space's rich text inside its mutations, and `local/blocks.ts` on a private space's plaintext,
// which a replicated handler sees only as an envelope (docs/spec/fields/sealed.yaml, Blind).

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
 * The fields that write `content` to a block whose children are `children`: the rich text, its
 * stamp in both places (`lib/rich.ts`, `rewritten`), and `text`, the plain copy the block search
 * index reads, since a search index reads strings alone (docs/spec/search/text.yaml, Rich).
 */
export function written<Id extends string>(
  children: { blocks?: Id[]; stamp?: number },
  content: Rich,
  blocks: Id[] | undefined = children.blocks,
) {
  return { ...rewritten(children, content, blocks), text: content.text };
}
