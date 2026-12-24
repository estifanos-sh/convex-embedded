/** `value` with writer `by`'s `at`th mark in the second of its two paragraphs, past column 40. */
export const marked = (value: string, by: number, at: number): string =>
  value
    .split("\n\n")
    .map((paragraph, k) => {
      if (k !== 2 * by + 1) return paragraph;
      const cut = paragraph.indexOf(" ", 40) + 1;
      return `${paragraph.slice(0, cut)}[w${by}r${at + 1}] ${paragraph.slice(cut)}`;
    })
    .join("\n\n");
