import { clipped, mapped, rewritten, scalarAt, scalars, typed, type Rich } from "../../lib/rich";
import { rebase } from "../../lib/title";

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
 * The fields that write `content` to `block`, whose children `blocks` become: the rich text, its
 * stamp in both places (`lib/rich.ts`, `rewritten`), and `text`, the copy the block search index
 * reads, since a search index reads no rich text (docs/spec/search/text.yaml, Rich). `text` is a
 * collaborative text, so its rendered value is the merged text (docs/spec/fields/log.yaml,
 * Rendered); it takes the change from the content the run read to `content`, laid onto `text` as
 * the run read it, never `content.text` itself: a replay reads the two at different states
 * (docs/spec/fields/merge.yaml, Reads), and a copy of one written over the other would undo
 * another writer's text there.
 */
export function written<Id extends string>(
  block: { children: { blocks?: Id[]; stamp?: number }; content: Rich; text: string },
  content: Rich,
  blocks: Id[] | undefined = block.children.blocks,
) {
  return {
    ...rewritten(block.children, content, blocks),
    text: rebase(block.text, block.content.text, content.text),
  };
}
