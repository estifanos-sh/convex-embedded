import type { Rich } from "../../../lib/rich";

import styles from "./editor.module.css";

/** A selection in a block's text, in UTF-16 units as its input counts them. */
export type Caret = { start: number; end: number };

const markClass: Record<string, string | undefined> = {
  bold: styles.bold,
  italic: styles.italic,
  underline: styles.underline,
  strike: styles.strike,
  code: styles.code,
};

/** The text a block's input shows: its text nodes in order, a trailing line break left out. */
export function textOf(element: HTMLElement): string {
  return element.textContent ?? "";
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

/** The offset in `element`'s text of the DOM point `node`, `offset`. */
function offsetOf(element: HTMLElement, node: Node, offset: number): number {
  const range = document.createRange();
  range.selectNodeContents(element);
  range.setEnd(node, offset);
  return range.toString().length;
}

/** The selection inside `element`, or `undefined` when the document's selection is elsewhere. */
export function caretOf(element: HTMLElement): Caret | undefined {
  const selection = document.getSelection();
  if (selection === null || selection.rangeCount === 0) return undefined;
  const range = selection.getRangeAt(0);
  if (!element.contains(range.startContainer) || !element.contains(range.endContainer))
    return undefined;
  const start = offsetOf(element, range.startContainer, range.startOffset);
  const end = range.collapsed ? start : offsetOf(element, range.endContainer, range.endOffset);
  return { start, end };
}

/** The DOM point at UTF-16 offset `at` of `element`'s text. */
function pointAt(element: HTMLElement, at: number): { node: Node; offset: number } {
  const walker = document.createTreeWalker(element, NodeFilter.SHOW_TEXT);
  let left = at;
  let last: Text | undefined;
  for (let node = walker.nextNode(); node !== null; node = walker.nextNode()) {
    if (!(node instanceof Text)) continue;
    last = node;
    if (left <= node.length) return { node, offset: left };
    left -= node.length;
  }
  return last === undefined ? { node: element, offset: 0 } : { node: last, offset: last.length };
}

/** The range `start` to `end` of `element`'s text (collapsed at `start`), for where it is drawn. */
export function rangeAt(element: HTMLElement, start: number, end = start): Range {
  const from = pointAt(element, start);
  const range = document.createRange();
  range.setStart(from.node, from.offset);
  if (end === start) range.collapse(true);
  else {
    const to = pointAt(element, end);
    range.setEnd(to.node, to.offset);
  }
  return range;
}

/** Selects `start` to `end` of `element`'s text. */
export function place(element: HTMLElement, caret: Caret): void {
  const selection = document.getSelection();
  if (selection === null) return;
  const from = pointAt(element, caret.start);
  const to = caret.end === caret.start ? from : pointAt(element, caret.end);
  selection.setBaseAndExtent(from.node, from.offset, to.node, to.offset);
}

/** Replaces `start` to `end` of `element`'s text with `inserted`, the caret after it. */
export function replace(element: HTMLElement, caret: Caret, inserted: string): string {
  const text = textOf(element);
  const next = text.slice(0, caret.start) + inserted + text.slice(caret.end);
  const at = caret.start + inserted.length;
  if (caret.start === caret.end && inserted !== "") {
    const { node, offset } = pointAt(element, caret.start);
    if (node instanceof Text) {
      node.insertData(offset, inserted);
      tail(element, next);
      place(element, { start: at, end: at });
      return next;
    }
  }
  lay(element, { text: next, marks: [] });
  place(element, { start: at, end: at });
  return next;
}

/** Keeps a line break after a text that ends in one, which would otherwise draw no last line. */
function tail(element: HTMLElement, text: string): void {
  const last = element.lastChild;
  const broken = last instanceof HTMLBRElement;
  if (text.endsWith("\n") && !broken) element.append(document.createElement("br"));
  else if (!text.endsWith("\n") && broken) last.remove();
}

/**
 * Lays `rich` into `element`: a span per run of equal marks (a link an anchor), offsets of the
 * marks counted in scalars as a row's are.
 */
export function lay(element: HTMLElement, rich: Rich): void {
  const { text, marks } = rich;
  const cuts = new Set<number>([0, text.length]);
  const spans = marks.map((mark) => {
    const from = utf16(text, mark.from);
    const to = utf16(text, mark.to);
    cuts.add(from);
    cuts.add(to);
    return { from, to, key: mark.key, value: mark.value };
  });
  const points = [...cuts].filter((at) => at <= text.length).sort((left, right) => left - right);
  const nodes: Node[] = [];
  for (let index = 0; index + 1 < points.length; index++) {
    const from = points[index] ?? 0;
    const to = points[index + 1] ?? from;
    if (to <= from) continue;
    const covering = spans.filter((span) => span.from <= from && span.to >= to);
    const classes = covering.flatMap((span) => {
      const name = markClass[span.key];
      return name !== undefined && span.value !== false && span.value !== null ? [name] : [];
    });
    const link = covering.find((span) => span.key === "link" && typeof span.value === "string");
    let node: Node = document.createTextNode(text.slice(from, to));
    if (classes.length > 0) {
      const span = document.createElement("span");
      span.className = classes.join(" ");
      span.append(node);
      node = span;
    }
    if (link !== undefined && typeof link.value === "string") {
      const anchor = document.createElement("a");
      anchor.href = link.value;
      anchor.className = styles.link ?? "";
      anchor.rel = "noreferrer";
      anchor.append(node);
      node = anchor;
    }
    nodes.push(node);
  }
  element.replaceChildren(...nodes);
  tail(element, text);
}
