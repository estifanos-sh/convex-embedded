/**
 * Each kind's values as the oracle writes and reads them: its seed, a write drawn over a view
 * (the next value and the {@link Intent} it means), and the {@link Observed} tokens of a value
 * read back. Text tokens are single UTF-16 units from U+4E00, list and tree tokens an item's `k`,
 * map values `m<n>`, each minted once a history.
 */
import type { Value } from "convex/values";

import { type Intent, type Kind, type Observed, PARTS, counted } from "./model";

type Item = Record<string, Value>;
type Flat = Exclude<Kind, "object">;

const KEYS = ["a", "b", "c", "d"] as const;
/** A paste's characters: past a chunk's bound in bytes (`component/chunked/container.ts`,
 * `BOUND`), so one write's value spans chunks. */
const PASTE = 1400;
/** The object's nested keys: the rest of its keys, and of its `meta`'s, are plain. */
const NESTED = new Set(["title", "items", "nodes", "meta"]);

const object = (value: Value | undefined): Item => {
  const out: Item = {};
  if (
    typeof value === "object" &&
    value !== null &&
    !Array.isArray(value) &&
    !(value instanceof ArrayBuffer)
  )
    for (const [key, held] of Object.entries(value)) if (held !== undefined) out[key] = held;
  return out;
};

const without = (item: Item, keys: (key: string) => boolean): Item =>
  Object.fromEntries(Object.entries(item).filter(([key]) => !keys(key)));

const items = (value: Value | undefined): Item[] =>
  Array.isArray(value)
    ? value.flatMap((item) =>
        typeof item === "object" &&
        item !== null &&
        !Array.isArray(item) &&
        !(item instanceof ArrayBuffer)
          ? [Object.fromEntries(Object.entries(item))]
          : [],
      )
    : [];

const text = (value: Value | undefined): string => (typeof value === "string" ? value : "");

/** An object's part `part` as its kind reads it: `meta` without its nested `note`, `top` the
 * object's plain keys alone. */
const part = (value: Value | undefined, name: string): Value => {
  const held = object(value);
  switch (name) {
    case "meta":
      return without(object(held.meta), (key) => key === "note");
    case "note":
      return object(held.meta).note ?? "";
    case "top":
      return without(held, (key) => key === "_id" || NESTED.has(key));
    case "title":
      return held.title ?? "";
    default:
      return held[name] ?? [];
  }
};

/** `value` with its part `name` replaced by `next`. */
const placed = (value: Value | undefined, name: string, next: Value): Value => {
  const held = object(value);
  switch (name) {
    case "meta": {
      const note = object(held.meta).note;
      return { ...held, meta: { ...object(next), ...(note === undefined ? {} : { note }) } };
    }
    case "note":
      return { ...held, meta: { ...object(held.meta), note: next } };
    case "top":
      return { ...without(held, (key) => !NESTED.has(key)), ...object(next) };
    default:
      return { ...held, [name]: next };
  }
};

const kindOf = (name: string): Flat => PARTS.find(([each]) => each === name)?.[1] ?? "map";

export class Tokens {
  #next = 0;

  /** `keys` is how many keys a map draws from: {@link KEYS}, then `k<n>` padded to 128
   * characters, so the growth sweep's 40 keys already pass a chunk's bound
   * (`component/chunked/container.ts`, `BOUND`) and only what grows past it grows. */
  constructor(private readonly keys: number = KEYS.length) {}

  static key(this: void, n: number): string {
    return KEYS[n] ?? `k${n}`.padEnd(128, "x");
  }

  #mint(kind: Kind): string {
    this.#next += 1;
    const code = 0x4e00 + this.#next;
    return kind === "text"
      ? String.fromCodePoint(code < 0xd800 ? code : code + 0x800)
      : kind === "map"
        ? `m${this.#next}`
        : `t${this.#next}`;
  }

  /** The row's first value: `size` items, a tree's nodes four to a parent by their index;
   * `named`, every item but each fourth naming an `_id` of three writers' indices,
   * `twin/values.rs` (`Tokens::seed`) the same but for a tree node's count ({@link counted}). */
  seed(kind: Kind, size: number, named = false): Value {
    const id = (at: number): Item =>
      named && at % 4 !== 3 ? { _id: `d${at % 3}.${size - 1 - at}` } : {};
    switch (kind) {
      case "object": {
        const meta = object(this.seed("map", size));
        return {
          ...object(this.seed("map", size)),
          title: this.seed("text", size),
          items: this.seed("list", size, named),
          nodes: this.seed("tree", Math.min(size, 400), named),
          meta: { ...meta, note: this.seed("text", Math.min(size, 40)) },
        };
      }
      case "text":
        return Array.from({ length: size }, () => this.#mint(kind)).join("");
      case "list":
        return Array.from({ length: size }, (_, at) => ({ ...id(at), k: this.#mint(kind), v: 0 }));
      case "tree":
        return Array.from({ length: size }, (_, at) => {
          const k = this.#mint(kind);
          return {
            ...id(at),
            k,
            v: 0,
            n: counted(k),
            ...(at === 0 ? {} : { parent: Math.floor((at - 1) / 4) }),
          };
        });
      case "map": {
        const out: Item = {};
        for (let n = 0; n < Math.min(size, this.keys); n += 1)
          out[Tokens.key(n)] = this.#mint(kind);
        return out;
      }
    }
  }

  /** A write over `view` at fractions `pick` (what) and `at` (where). */
  write(kind: Kind, view: Value, pick: number, at: number): { next: Value; intent: Intent } {
    switch (kind) {
      case "object": {
        const scaled = pick * PARTS.length;
        const index = Math.min(PARTS.length - 1, Math.floor(scaled));
        const [name, inner] = PARTS[index] ?? ["top", "map"];
        const { next, intent } = this.write(inner, part(view, name), scaled - index, at);
        return { next: placed(view, name, next), intent: { op: "part", part: name, intent } };
      }
      case "text": {
        const held = text(view);
        const units = Array.from(held);
        if (pick < 0.6 || units.length === 0) {
          const index = Math.floor(at * (units.length + 1));
          const tokens = Array.from(
            { length: pick >= 0.57 && pick < 0.6 ? PASTE : 1 + (Math.floor(pick * 5) % 3) },
            () => this.#mint(kind),
          );
          const next = [...units.slice(0, index), ...tokens, ...units.slice(index)].join("");
          return {
            next,
            intent: {
              op: "insert",
              tokens,
              after: units[index - 1] ?? null,
              before: units[index] ?? null,
            },
          };
        }
        const index = Math.min(units.length - 1, Math.floor(at * units.length));
        const token = units[index] ?? "";
        return {
          next: [...units.slice(0, index), ...units.slice(index + 1)].join(""),
          intent: { op: "delete", token },
        };
      }
      case "list": {
        const held = items(view);
        if (pick < 0.5 || held.length === 0) {
          const index = Math.floor(at * (held.length + 1));
          const token = this.#mint(kind);
          const next = [...held.slice(0, index), { k: token, v: 0 }, ...held.slice(index)];
          return {
            next,
            intent: {
              op: "insert",
              tokens: [token],
              after: Tokens.#k(held[index - 1]),
              before: Tokens.#k(held[index]),
              v: 0,
            },
          };
        }
        const index = Math.min(held.length - 1, Math.floor(at * held.length));
        const token = Tokens.#k(held[index]) ?? "";
        if (pick < 0.75)
          return {
            next: [...held.slice(0, index), ...held.slice(index + 1)],
            intent: { op: "delete", token },
          };
        const v = this.#next + 1;
        this.#next += 1;
        return {
          next: held.map((item, i) => (i === index ? { ...item, v } : item)),
          intent: { op: "set", token, v },
        };
      }
      case "tree": {
        const held = items(view);
        const ids = new Map<string, string>();
        for (const item of held) {
          const [id, k] = [item._id, item.k];
          if (typeof id === "string" && typeof k === "string") ids.set(id, k);
        }
        const parentOf = (item: Item): string | null =>
          typeof item.parent === "string"
            ? (ids.get(item.parent) ?? null)
            : typeof item.parent === "number"
              ? Tokens.#k(held[item.parent])
              : null;
        if (pick >= 0.8 && held.length > 0) {
          const index = Math.min(held.length - 1, Math.floor(at * held.length));
          const token = Tokens.#k(held[index]) ?? "";
          const v = this.#next + 1;
          this.#next += 1;
          return {
            next: held.map((item, i) => (i === index ? { ...item, v } : item)),
            intent: { op: "set", token, v },
          };
        }
        const under =
          pick < 0.4 || held.length === 0 ? undefined : held[Math.floor(at * held.length)];
        const parent = under === undefined ? null : Tokens.#k(under);
        const id = under?._id;
        const siblings = held.filter((item) => parentOf(item) === parent);
        const token = this.#mint(kind);
        const node: Item = {
          k: token,
          v: 0,
          n: counted(token),
          ...(typeof id === "string"
            ? { parent: id }
            : under === undefined
              ? {}
              : { parent: held.indexOf(under) }),
        };
        return {
          next: [...held, node],
          intent: {
            op: "insert",
            tokens: [token],
            after: Tokens.#k(siblings[siblings.length - 1]),
            before: null,
            parent,
            v: 0,
          },
        };
      }
      case "map": {
        const held: Item = {};
        if (
          typeof view === "object" &&
          view !== null &&
          !Array.isArray(view) &&
          !(view instanceof ArrayBuffer)
        )
          for (const [key, value] of Object.entries(view))
            if (value !== undefined) held[key] = value;
        const key = Tokens.key(Math.min(this.keys - 1, Math.floor(at * this.keys)));
        if (pick < 0.8) {
          const value = this.#mint(kind);
          return { next: { ...held, [key]: value }, intent: { op: "assign", key, value } };
        }
        if (!(key in held)) {
          const value = this.#mint(kind);
          return { next: { ...held, [key]: value }, intent: { op: "assign", key, value } };
        }
        const next = { ...held };
        Reflect.deleteProperty(next, key);
        return { next, intent: { op: "assign", key, value: null } };
      }
    }
  }

  /** `intent` written again over `view`, as a device keys an unsent write again on the state it
   * landed (docs/spec/fields/log.yaml, Stray): the value it leaves, or `undefined` where the
   * view no longer holds what it names (a tree node's parent). */
  static apply(this: void, kind: Kind, view: Value, intent: Intent): Value | undefined {
    if (intent.op === "part") {
      if (kind !== "object") return view;
      const next = Tokens.apply(kindOf(intent.part), part(view, intent.part), intent.intent);
      return next === undefined ? undefined : placed(view, intent.part, next);
    }
    switch (kind) {
      case "object":
        return view;
      case "text": {
        const units = Array.from(text(view));
        const find = (token: string | null): number =>
          token === null ? -1 : units.indexOf(Array.from(token)[0] ?? "");
        if (intent.op === "delete") {
          const at = find(intent.token);
          return at < 0 ? view : [...units.slice(0, at), ...units.slice(at + 1)].join("");
        }
        if (intent.op !== "insert") return view;
        const after = find(intent.after);
        const before = find(intent.before);
        const at = after >= 0 ? after + 1 : before >= 0 ? before : units.length;
        const tokens = intent.tokens.map((token) => Array.from(token)[0] ?? "");
        return [...units.slice(0, at), ...tokens, ...units.slice(at)].join("");
      }
      case "list":
      case "tree": {
        const held = items(view);
        const find = (token: string | null): number =>
          token === null ? -1 : held.findIndex((item) => item.k === token);
        switch (intent.op) {
          case "delete": {
            const at = find(intent.token);
            return at < 0 ? view : [...held.slice(0, at), ...held.slice(at + 1)];
          }
          case "set": {
            const at = find(intent.token);
            return at < 0
              ? view
              : held.map((item, i) => (i === at ? { ...item, v: intent.v } : item));
          }
          case "insert": {
            const nodes = intent.tokens.map((token): Item => ({
              k: token,
              v: intent.v ?? 0,
              ...(kind === "tree" ? { n: counted(token) } : {}),
            }));
            if (kind === "tree") {
              const parent = intent.parent ?? null;
              const under = find(parent);
              if (parent !== null && under < 0) return undefined;
              const id = held[under]?._id;
              const placed = nodes.map((node) =>
                parent === null ? node : { ...node, parent: typeof id === "string" ? id : under },
              );
              return [...held, ...placed];
            }
            const after = find(intent.after);
            const before = find(intent.before);
            const at = after >= 0 ? after + 1 : before >= 0 ? before : held.length;
            return [...held.slice(0, at), ...nodes, ...held.slice(at)];
          }
          default:
            return view;
        }
      }
      case "map": {
        if (intent.op !== "assign") return view;
        const held: Item = {};
        if (
          typeof view === "object" &&
          view !== null &&
          !Array.isArray(view) &&
          !(view instanceof ArrayBuffer)
        )
          for (const [key, value] of Object.entries(view))
            if (value !== undefined) held[key] = value;
        if (intent.value === null) Reflect.deleteProperty(held, intent.key);
        else held[intent.key] = intent.value;
        return held;
      }
    }
  }

  /** Whether a plain writer can write `value` back by identity: every list or tree item carries
   * the `_id` the field holds it by (docs/spec/fields/kinds.yaml, Opaque). */
  static identified(this: void, kind: Kind, value: Value): boolean {
    if (kind === "object")
      return (
        Tokens.identified("list", part(value, "items")) &&
        Tokens.identified("tree", part(value, "nodes"))
      );
    if (kind !== "list" && kind !== "tree") return true;
    return items(value).every((item) => typeof item._id === "string");
  }

  static #k(this: void, item: Item | undefined): string | null {
    return typeof item?.k === "string" ? item.k : null;
  }

  /** A plain write's text, where `intent` writes one: the text it leaves, the text part it names
   * in an object, and the characters it minted. */
  static plain(
    this: void,
    kind: Kind,
    next: Value,
    intent: Intent,
  ):
    | { readonly text: string; readonly part?: string; readonly fresh: readonly string[] }
    | undefined {
    const fresh = (written: Intent): string[] =>
      written.op === "insert" ? [...written.tokens] : [];
    if (kind === "text" && typeof next === "string") return { text: next, fresh: fresh(intent) };
    if (kind !== "object" || intent.op !== "part" || kindOf(intent.part) !== "text")
      return undefined;
    return { text: text(part(next, intent.part)), part: intent.part, fresh: fresh(intent.intent) };
  }

  /** What a reader can tell of `value`, as tokens. */
  static observe(this: void, kind: Kind, value: Value | undefined): Observed {
    const v = new Map<string, number>();
    const parent = new Map<string, string | null>();
    const keys = new Map<string, string>();
    switch (kind) {
      case "object":
        return {
          order: [],
          v,
          parent,
          keys,
          parts: new Map(
            PARTS.map(([name, inner]) => [name, Tokens.observe(inner, part(value, name))] as const),
          ),
        };
      case "text":
        return { order: Array.from(text(value)), v, parent, keys };
      case "list":
      case "tree": {
        const held = items(value);
        const ids = new Map<string, string>();
        for (const item of held)
          if (typeof item._id === "string" && typeof item.k === "string") ids.set(item._id, item.k);
        const order = held.map((item) => (typeof item.k === "string" ? item.k : "?"));
        const counts = new Map<string, number>();
        for (const item of held) {
          if (typeof item.k !== "string") continue;
          if (typeof item.v === "number") v.set(item.k, item.v);
          if (kind === "tree") counts.set(item.k, Number(item.n));
          if (kind === "tree")
            parent.set(
              item.k,
              typeof item.parent === "string"
                ? (ids.get(item.parent) ?? `?${item.parent}`)
                : typeof item.parent === "number"
                  ? (Tokens.#k(held[item.parent]) ?? `?${item.parent}`)
                  : null,
            );
        }
        return { order, v, parent, keys, counts };
      }
      case "map":
        if (
          typeof value === "object" &&
          value !== null &&
          !Array.isArray(value) &&
          !(value instanceof ArrayBuffer)
        )
          for (const [key, held] of Object.entries(value))
            if (key !== "_id")
              keys.set(key, typeof held === "string" ? held : JSON.stringify(held));
        return { order: [], v, parent, keys };
    }
  }
}
