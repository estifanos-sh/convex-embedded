import type { Value } from "convex/values";

/** A block's props, as BlockNote wrote them and every demo reads them. */
export type Props = Record<string, Value>;

/** A slash menu entry: what it is called, the words that find it, and the block it makes. */
export type Kind = {
  readonly id: string;
  readonly label: string;
  readonly hint: string;
  readonly type: string;
  readonly props: Props;
  readonly words: readonly string[];
};

/** The props BlockNote gives a new paragraph, so the other editors show one written here as their own. */
export const paragraph: Props = {
  backgroundColor: "default",
  textColor: "default",
  textAlignment: "left",
};

/** The props every block keeps when its type changes. */
const shared = new Set(["backgroundColor", "textColor"]);

/** The props BlockNote gives a new block of `type`. */
export function defaults(type: string): Props {
  switch (type) {
    case "heading":
      return { ...paragraph, level: 1, isToggleable: false };
    case "checkListItem":
      return { ...paragraph, checked: false };
    case "quote":
      return { backgroundColor: "default", textColor: "default" };
    case "codeBlock":
      return { language: "text" };
    case "divider":
      return {};
    default:
      return paragraph;
  }
}

/** The props a block turned into `type` with `props` holds: the type's, what it kept, and the asked. */
export function turned(from: Props, type: string, props: Props): Props {
  const kept = Object.fromEntries(Object.entries(from).filter(([key]) => shared.has(key)));
  return { ...defaults(type), ...kept, ...props };
}

/** The list blocks: Enter continues them, and Enter on an empty one leaves its list. */
export const lists = new Set([
  "bulletListItem",
  "numberedListItem",
  "checkListItem",
  "toggleListItem",
]);

/** The block Enter makes after one of `type` with `props`: the list continued, else a paragraph. */
export function continued(type: string, props: Props): { type: string; props: Props } {
  if (!lists.has(type)) return { type: "paragraph", props: paragraph };
  return { type, props: type === "checkListItem" ? { ...props, checked: false } : props };
}

/**
 * The number a block of `type` shows after a sibling numbered `previous` (0 for none): the list's
 * next, else its own `start`, else 1; 0 for a block that is no numbered item.
 */
export function numbered(previous: number, type: string, start: Value | undefined): number {
  if (type !== "numberedListItem") return 0;
  if (previous !== 0) return previous + 1;
  return typeof start === "number" ? start : 1;
}

/**
 * The number each of `blocks`, in reading order, shows: a numbered item counts on from the item
 * before it at its depth, as the editor lays a list ({@link numbered}).
 */
export function numbers(
  blocks: readonly { readonly type: string; readonly depth: number; readonly props: Props }[],
): number[] {
  const last: number[] = [];
  return blocks.map(({ type, depth, props }) => {
    last.length = depth + 1;
    const next = numbered(last[depth] ?? 0, type, props.start);
    last[depth] = next;
    return next;
  });
}

/** The blocks that hold no text of their own. */
export const solid = new Set(["divider", "image", "file", "audio", "video", "table"]);

export const kinds: readonly Kind[] = [
  {
    id: "text",
    label: "Text",
    hint: "Plain writing",
    type: "paragraph",
    props: {},
    words: ["paragraph", "plain"],
  },
  {
    id: "h1",
    label: "Heading 1",
    hint: "Large section heading",
    type: "heading",
    props: { level: 1 },
    words: ["title", "#"],
  },
  {
    id: "h2",
    label: "Heading 2",
    hint: "Medium section heading",
    type: "heading",
    props: { level: 2 },
    words: ["subtitle", "##"],
  },
  {
    id: "h3",
    label: "Heading 3",
    hint: "Small section heading",
    type: "heading",
    props: { level: 3 },
    words: ["###"],
  },
  {
    id: "bullet",
    label: "Bulleted list",
    hint: "A simple list",
    type: "bulletListItem",
    props: {},
    words: ["unordered", "ul", "-"],
  },
  {
    id: "number",
    label: "Numbered list",
    hint: "A list in order",
    type: "numberedListItem",
    props: {},
    words: ["ordered", "ol", "1."],
  },
  {
    id: "todo",
    label: "To-do list",
    hint: "Track tasks",
    type: "checkListItem",
    props: { checked: false },
    words: ["check", "task", "[]"],
  },
  {
    id: "toggle",
    label: "Toggle list",
    hint: "Hide what is under it",
    type: "toggleListItem",
    props: {},
    words: ["collapse", "fold"],
  },
  {
    id: "quote",
    label: "Quote",
    hint: "Set a passage apart",
    type: "quote",
    props: {},
    words: ["blockquote", ">"],
  },
  {
    id: "code",
    label: "Code",
    hint: "A snippet in monospace",
    type: "codeBlock",
    props: {},
    words: ["snippet", "```"],
  },
  {
    id: "divider",
    label: "Divider",
    hint: "A line between sections",
    type: "divider",
    props: {},
    words: ["rule", "line", "hr", "---"],
  },
  {
    id: "callout",
    label: "Callout",
    hint: "Make it stand out",
    type: "callout",
    props: {},
    words: ["note", "info", "tip"],
  },
  {
    id: "image",
    label: "Image",
    hint: "Upload or paste a picture",
    type: "image",
    props: {},
    words: ["photo", "picture", "img", "file"],
  },
];

/** The kinds whose label, id or words start with a word of `query`. */
export function matching(query: string): readonly Kind[] {
  const wanted = query.trim().toLowerCase();
  if (wanted === "") return kinds;
  return kinds.filter((kind) =>
    [kind.label.toLowerCase(), kind.id, ...kind.words].some(
      (word) => word.startsWith(wanted) || word.split(" ").some((part) => part.startsWith(wanted)),
    ),
  );
}

/**
 * The slash command typed before `cursor` of `text`: where its `/` stands and what follows it, when
 * the `/` opens the line or follows a space and nothing after it is a space.
 */
export function slashed(
  text: string,
  cursor: number,
): { start: number; query: string } | undefined {
  const before = text.slice(0, cursor);
  const start = before.lastIndexOf("/");
  if (start < 0) return undefined;
  const query = before.slice(start + 1);
  if (start > 0 && !/\s/.test(before[start - 1] ?? "")) return undefined;
  return /\s/.test(query) ? undefined : { start, query };
}

/** The markdown a paragraph's start turns into a kind of block, BlockNote's own shortcuts. */
export const shortcuts: ReadonlyMap<string, { type: string; props: Props }> = new Map<
  string,
  { type: string; props: Props }
>([
  ["# ", { type: "heading", props: { level: 1 } }],
  ["## ", { type: "heading", props: { level: 2 } }],
  ["### ", { type: "heading", props: { level: 3 } }],
  ["- ", { type: "bulletListItem", props: {} }],
  ["* ", { type: "bulletListItem", props: {} }],
  ["1. ", { type: "numberedListItem", props: {} }],
  ["[] ", { type: "checkListItem", props: {} }],
  ["[ ] ", { type: "checkListItem", props: {} }],
  ["[x] ", { type: "checkListItem", props: { checked: true } }],
  ["> ", { type: "quote", props: {} }],
  ["```", { type: "codeBlock", props: {} }],
]);
