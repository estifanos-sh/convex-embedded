import type { Value } from "convex/values";

import type { Draw, Shape } from "./walked";

const BASE = 4_097;
const HEADING = "Heading";

const scalars = (value: Value): string[] => {
  if (typeof value === "string") return Array.from(value);
  if (typeof value !== "object" || value === null || Array.isArray(value)) return [];
  const held = Reflect.get(value, "text") ?? Reflect.get(value, "body");
  return typeof held === "string" ? Array.from(held) : [];
};

const edited = (held: Value, draw: Draw, k: number, deletes: boolean, char: number): string => {
  const chars = scalars(held);
  const pos = draw(Math.max(chars.length, 1));
  if (deletes && k % 3 === 0 && chars.length > 1) chars.splice(pos, 1);
  else chars.splice(Math.min(pos, chars.length), 0, String.fromCodePoint(char + (k % 20_000)));
  return chars.join("");
};

const marked = (text: string, draw: Draw, k: number): Value => {
  const end = Array.from(text).length;
  const from = draw(Math.max(end, 1));
  return {
    text,
    marks:
      k % 4 === 0 ? [] : [{ from, to: Math.min(end, from + 1 + draw(8)), key: "b", value: true }],
  };
};

export class Shapes {
  static readonly text: Shape = {
    name: "text",
    kind: { kind: "text" },
    seed: "a".repeat(BASE),
    next: (held, draw, k) => edited(held, draw, k, false, 0x4e00),
  };

  static readonly edits: Shape = {
    name: "edits",
    kind: { kind: "text" },
    seed: "a".repeat(BASE),
    next: (held, draw, k) => edited(held, draw, k, true, 0x4e00),
  };

  static readonly rich: Shape = {
    name: "rich",
    kind: { kind: "rich" },
    seed: { text: "a".repeat(BASE), marks: [] },
    next: (held, draw, k) => marked(edited(held, draw, k, true, 0x4e00), draw, k),
  };

  static readonly keyed: Shape = {
    name: "keyed",
    kind: { kind: "map", fields: [["body", { kind: "text" }]] },
    seed: { body: "a".repeat(BASE) },
    next: (held, draw, k) => ({ body: edited(held, draw, k, true, 0x4e00) }),
  };

  static readonly toggled: Shape = {
    name: "toggled",
    kind: { kind: "rich" },
    seed: { text: `${HEADING}\n${"a".repeat(BASE)}`, marks: [] },
    next: (held, _draw, k) => ({
      text: scalars(held).join(""),
      marks: k % 2 === 1 ? [{ from: 0, to: HEADING.length, key: "b", value: true }] : [],
    }),
  };

  static readonly paged: Shape = {
    name: "paged",
    kind: { kind: "text" },
    seed: "a".repeat(40_000),
    next: (held, draw, k) => {
      const chars = scalars(held);
      const pos = k % 2 === 0 ? draw(50) : chars.length - draw(50);
      chars.splice(pos, 0, String.fromCodePoint(0x4e00 + (k % 20_000)));
      return chars.join("");
    },
  };

  static readonly list: Shape = {
    name: "list",
    kind: { kind: "list", item: { kind: "value" } },
    seed: [0],
    next: (held, _draw, k) => {
      const items = Array.isArray(held) ? held : [];
      return k % 3 === 0 && items.length > 0 ? items.slice(1) : [...items, k];
    },
  };

  static readonly count: Shape = {
    name: "count",
    kind: { kind: "count" },
    seed: 0,
    next: (held) => (typeof held === "number" ? held : 0) + 1,
  };

  static readonly cell: Shape = {
    name: "cell",
    kind: { kind: "cell" },
    seed: "x",
    next: (_held, _draw, k) => `v${k}`,
  };

  static inserted(this: void, held: Value, draw: Draw, k: number): Value {
    return Shapes.#wrapped(held, edited(held, draw, k, false, 0x3041));
  }

  static deleted(this: void, held: Value, draw: Draw, k: number): Value {
    const chars = scalars(held);
    const own = chars.flatMap((char, at) => ((char.codePointAt(0) ?? 0) >= 0x4e00 ? [at] : []));
    const at = own[draw(Math.max(own.length, 1))];
    if (at === undefined) return Shapes.inserted(held, draw, k);
    chars.splice(at, 1);
    return Shapes.#wrapped(held, chars.join(""));
  }

  static italic(this: void, held: Value, draw: Draw): Value {
    const chars = scalars(held);
    const own = chars.flatMap((char, at) => ((char.codePointAt(0) ?? 0) >= 0x4e00 ? [at] : []));
    const from = own[draw(Math.max(own.length, 1))] ?? 0;
    const marks =
      typeof held === "object" && held !== null && !Array.isArray(held)
        ? Reflect.get(held, "marks")
        : undefined;
    return {
      text: chars.join(""),
      marks: [
        ...(Array.isArray(marks) ? marks : []),
        { from, to: Math.min(chars.length, from + 3), key: "i", value: true },
      ],
    };
  }

  static #wrapped(this: void, held: Value, text: string): Value {
    if (typeof held !== "object" || held === null || Array.isArray(held)) return text;
    if ("body" in held) return { body: text };
    const marks = Reflect.get(held, "marks");
    return { text, marks: Array.isArray(marks) ? marks : [] };
  }
}
