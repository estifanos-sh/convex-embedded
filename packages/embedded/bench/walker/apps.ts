/**
 * The applications the harness drives: one mutation per schema, a function of the value it reads
 * and four numbers, as a replicated mutation's handler is a function of its base and arguments.
 * `crates/bench-merge/src/merge/apps.rs` is the same.
 */
import { CommitTsPlaceholder, type Value } from "convex/values";

// The application's own reading of the values it holds: it is bundled into the bench's Convex
// functions, which reach the package through its entries alone.

/** Strings in code point order, as Rust orders `str`. */
function compareText(left: string, right: string): number {
  const a = Array.from(left);
  const b = Array.from(right);
  for (let at = 0; at < Math.min(a.length, b.length); at++) {
    const diff = (a[at]?.codePointAt(0) ?? 0) - (b[at]?.codePointAt(0) ?? 0);
    if (diff !== 0) return diff;
  }
  return a.length - b.length;
}

type Fields = { [key: string]: Value | undefined };

class Values {
  static object(value: Value | undefined): Fields | undefined {
    if (
      value === null ||
      value === undefined ||
      typeof value !== "object" ||
      Array.isArray(value) ||
      value instanceof ArrayBuffer ||
      value instanceof CommitTsPlaceholder
    )
      return undefined;
    return value;
  }

  static get(value: Value | undefined, key: string): Value | undefined {
    return Values.object(value)?.[key];
  }

  static items(value: Value | undefined): readonly Value[] {
    return Array.isArray(value) ? value : [];
  }

  static text(value: Value | undefined): string {
    return typeof value === "string" ? value : "";
  }

  /** The mix holds numbers, strings, booleans and null under marks: equal as JSON spells them. */
  static equal(a: Value | undefined, b: Value | undefined): boolean {
    return a === undefined || b === undefined ? a === b : JSON.stringify(a) === JSON.stringify(b);
  }
}

function number(value: Value | undefined): number {
  return typeof value === "number" ? value : 0;
}

const WORDS = ["a", "bc", "def", "x", "yz", "hello "] as const;

type Params = readonly [number, number, number, number];
type Marks = Map<string, Value>;

const word = (at: number): string => WORDS[at % WORDS.length] as string;

function set(value: Value, key: string, to: Value): Value {
  return { ...Values.object(value), [key]: to };
}

export class Apps {
  /** The values an `ids` edit writes: minted ids beside plain strings, so both encodings run. */
  static readonly IDS: readonly string[] = [
    "blocks|000000000000000000000000000000007e76",
    "b1",
    "blocks|000000000000000000000000000000028078",
    "b3",
    "blocks|00000000000000000000000000000004827a",
    "b5",
  ];

  /** Apply schema `kind`'s mutation `params` to `value`. */
  static mutate(kind: string, value: Value, params: Params): Value {
    switch (kind) {
      case "text":
        return Apps.#text(value, params);
      case "rich":
        return Apps.#rich(value, params);
      case "list":
        return Apps.#list(value, params);
      case "tree":
        return Apps.#tree(
          value,
          params,
          (p) => ({ v: p[1] % 100 }),
          (node, p) => set(node, "v", p[1] % 100),
        );
      case "cycle": {
        const count = Forest.read(value).order().length;
        const op = count < 5 || params[0] % 6 === 0 ? 0 : 2;
        return Apps.#tree(
          value,
          [op, params[1], params[2], params[3]],
          (p) => ({ v: p[1] % 100 }),
          (node) => node,
        );
      }
      case "map":
        return Apps.#map(value, params);
      case "set":
        return Apps.#toggle(value, params[1] % 20);
      case "count":
        return number(value) + (params[1] % 7) - 3;
      case "cell":
        return params[0] % 3 === 0 ? word(params[1]) : params[1] % 100;
      case "doc":
        return Apps.#doc(value, params);
      case "ids":
        return Apps.#ids(value, params);
      case "optional":
        return Apps.#optional(value, params);
      default:
        return value;
    }
  }

  /** The handler a divergent push runs on the deployment: the same mutation, other arguments. */
  static diverge(params: Params): Params {
    return [params[0], params[1] ^ 1, (params[2] + 1) >>> 0, params[3]];
  }

  static #text(value: Value, params: Params): Value {
    const chars = Array.from(Values.text(value));
    const len = chars.length;
    if (params[0] % 2 === 0 || len === 0) {
      const at = params[2] % (len + 1);
      chars.splice(at, 0, ...Array.from(word(params[1])));
    } else {
      const at = params[2] % len;
      const end = Math.min(at + 1 + (params[3] % 3), len);
      chars.splice(at, end - at);
    }
    return chars.join("");
  }

  static #rich(value: Value, params: Params): Value {
    const chars = Array.from(Values.text(Values.get(value, "text")));
    const marks: Marks[] = chars.map(() => new Map());
    for (const mark of Values.items(Values.get(value, "marks"))) {
      const from = Math.round(number(Values.get(mark, "from")));
      const to = Math.min(Math.round(number(Values.get(mark, "to"))), chars.length);
      const key = Values.text(Values.get(mark, "key"));
      const held = Values.get(mark, "value") ?? null;
      for (let at = from; at < to; at++) (marks[at] as Marks).set(key, held);
    }
    const len = chars.length;
    const op = params[0] % 3;
    if (op === 2 && len > 0) {
      const keys = ["b", "i", "c"] as const;
      const key = keys[params[1] % keys.length] as string;
      const from = params[2] % len;
      const to = Math.min(from + 1 + (params[3] % 6), len);
      const clear = Math.floor(params[1] / 3) % 3 === 0;
      const held: Value =
        key === "c" ? (["red", "blue"][Math.floor(params[1] / 9) % 2] as string) : true;
      for (let at = from; at < to; at++) {
        if (clear) (marks[at] as Marks).delete(key);
        else (marks[at] as Marks).set(key, held);
      }
    } else if (op === 1 && len > 0) {
      const at = params[2] % len;
      const end = Math.min(at + 1 + (params[3] % 3), len);
      chars.splice(at, end - at);
      marks.splice(at, end - at);
    } else {
      const at = params[2] % (len + 1);
      const added = Array.from(word(params[1]));
      const carried: Marks = new Map();
      const before = marks[at - 1];
      const after = marks[at];
      if (at > 0 && before !== undefined && after !== undefined && params[3] % 4 !== 0)
        for (const [key, held] of before)
          if (Values.equal(after.get(key), held)) carried.set(key, held);
      chars.splice(at, 0, ...added);
      marks.splice(at, 0, ...added.map(() => new Map(carried)));
    }
    return Apps.richValue(chars, marks);
  }

  static richValue(chars: readonly string[], marks: readonly Marks[]): Value {
    const runs: [number, string, number, Value][] = [];
    const keys = new Set<string>();
    for (const held of marks) for (const key of held.keys()) keys.add(key);
    for (const key of [...keys].sort(compareText)) {
      let open: [number, Value] | undefined;
      marks.forEach((held, at) => {
        const here = held.get(key);
        if (open !== undefined && here !== undefined && Values.equal(open[1], here)) return;
        if (open !== undefined) runs.push([open[0], key, at, open[1]]);
        open = here === undefined ? undefined : [at, here];
      });
      const last = open as [number, Value] | undefined;
      if (last !== undefined) runs.push([last[0], key, marks.length, last[1]]);
    }
    runs.sort((a, b) => a[0] - b[0] || compareText(a[1], b[1]));
    return {
      marks: runs.map(([from, key, to, held]) => ({ from, key, to, value: held })),
      text: chars.join(""),
    };
  }

  static #list(value: Value, params: Params): Value {
    const items = [...Values.items(value)];
    const len = items.length;
    const op = len === 0 ? 0 : params[0] % 5;
    if (op === 1) items.splice(params[2] % len, 1);
    else if (op === 2) {
      const [item] = items.splice(params[2] % len, 1);
      items.splice(params[3] % len, 0, item as Value);
    } else if (op === 3) {
      const at = params[2] % len;
      items[at] = set(items[at] as Value, "v", params[1] % 100);
    } else if (op === 4) {
      const at = params[2] % len;
      const held = number(Values.get(items[at], "n"));
      items[at] = set(items[at] as Value, "n", held + (params[1] % 5) - 2);
    } else items.splice(params[2] % (len + 1), 0, { n: 0, v: params[1] % 100 });
    return items;
  }

  static #tree(
    value: Value,
    params: Params,
    fresh: (params: Params) => Value,
    edit: (node: Value, params: Params) => Value,
  ): Value {
    const forest = Forest.read(value);
    const order = forest.order();
    const count = order.length;
    const op = count === 0 ? 0 : params[0] % 4;
    if (op === 1) {
      const node = order[params[2] % count] as number;
      forest.holder(node).splice(forest.holder(node).indexOf(node), 1);
    } else if (op === 2) {
      const node = order[params[2] % count] as number;
      const target = params[3] % (count + 1);
      const under = order[target];
      if (under !== undefined && forest.within(under, node)) return value;
      const holder = forest.holder(node);
      holder.splice(holder.indexOf(node), 1);
      const list =
        under === undefined ? forest.roots : (forest.nodes[under] as [Value, number[]])[1];
      list.splice(params[1] % (list.length + 1), 0, node);
    } else if (op === 3) {
      const node = order[params[2] % count] as number;
      const held = forest.nodes[node] as [Value, number[]];
      held[0] = edit(held[0], params);
    } else {
      const target = params[2] % (count + 1);
      const at = forest.nodes.length;
      forest.nodes.push([fresh(params), []]);
      const under = order[target];
      const list =
        under === undefined ? forest.roots : (forest.nodes[under] as [Value, number[]])[1];
      list.splice(params[3] % (list.length + 1), 0, at);
    }
    return forest.write(forest.roots);
  }

  /**
   * A list of plain values, as `e.list(v.id(...))` holds a row order: a value inserted (often one
   * the list already holds), dropped, moved, or replaced by another.
   */
  static #ids(value: Value, params: Params): Value {
    const items = [...Values.items(value)];
    const len = items.length;
    const fresh = Apps.IDS[params[1] % 6] ?? "b1";
    const op = len === 0 ? 0 : params[0] % 4;
    if (op === 1) items.splice(params[2] % len, 1);
    else if (op === 2) {
      const [item] = items.splice(params[2] % len, 1);
      items.splice(params[3] % len, 0, item ?? null);
    } else if (op === 3) items[params[2] % len] = fresh;
    else items.splice(params[2] % (len + 1), 0, fresh);
    return items;
  }

  static #toggle(value: Value, member: number): Value {
    const members = [...Values.items(value)];
    const at = members.findIndex((held) => held === member);
    if (at >= 0) members.splice(at, 1);
    else members.push(member);
    return members;
  }

  static #map(value: Value, params: Params): Value {
    const keys = ["a", "b", "c", "d", "e"] as const;
    const key = keys[params[1] % keys.length] as string;
    const fields: Fields = { ...Values.object(value) };
    const op = params[0] % 4;
    if (op === 0) fields[key] = params[2] % 100;
    else if (op === 1) delete fields[key];
    else if (op === 2) fields["tags"] = Apps.#toggle(fields["tags"] ?? [], params[2] % 10);
    else fields["score"] = number(fields["score"]) + (params[2] % 5) - 2;
    return fields;
  }

  /**
   * A document whose optional cell is absent until a write assigns it, and absent again once a
   * write drops its key, beside a plain key written and dropped while the cell stands as it is.
   */
  static #optional(value: Value, params: Params): Value {
    const fields: Fields = { ...Values.object(value) };
    const op = params[0] % 4;
    if (op === 0) fields["cell"] = params[1] % 2 === 0 ? word(params[2]) : params[2] % 100;
    else if (op === 1) delete fields["cell"];
    else if (op === 2) fields["note"] = params[2] % 100;
    else delete fields["note"];
    return fields;
  }

  static #doc(value: Value, params: Params): Value {
    const blocks = Values.get(value, "blocks") ?? [];
    const op = params[0] % 8;
    const sub: Params = [
      params[3] % 3,
      params[1],
      Math.floor(params[2] / 7),
      Math.floor(params[3] / 3),
    ];
    const empty = (): Value => Apps.richValue([], []);
    if (op <= 3)
      return set(
        value,
        "blocks",
        Apps.#tree(
          blocks,
          [op, params[1], params[2], params[3]],
          (p) => ({ content: empty(), type: ["p", "h1", "li"][p[1] % 3] as string }),
          (node, p) => set(node, "type", ["p", "h1", "li"][p[1] % 3] as string),
        ),
      );
    if (op === 7)
      return set(value, "title", Apps.#rich(Values.get(value, "title") ?? empty(), sub));
    return set(
      value,
      "blocks",
      Apps.#tree(
        blocks,
        [3, params[1], params[2], params[3]],
        () => ({ content: empty(), type: "p" }),
        (node) => set(node, "content", Apps.#rich(Values.get(node, "content") ?? empty(), sub)),
      ),
    );
  }
}

/** A tree as nodes, each with its fields and its children's indices, read from and written as one
 * array of nodes in pre-order, each naming its parent by `_id`, or by its index for a parent the
 * write places new. */
class Forest {
  readonly nodes: [Value, number[]][] = [];
  readonly roots: number[] = [];

  static read(value: Value): Forest {
    const forest = new Forest();
    const nodes = Values.items(value);
    const named = new Map<string, number>();
    nodes.forEach((node, at) => {
      const id = Values.get(node, "_id");
      if (typeof id === "string") named.set(id, at);
    });
    for (const node of nodes) {
      const fields: Fields = { ...Values.object(node) };
      delete fields["parent"];
      forest.nodes.push([fields, []]);
    }
    nodes.forEach((node, at) => {
      const parent = Values.get(node, "parent");
      const under =
        typeof parent === "string"
          ? named.get(parent)
          : typeof parent === "number" && Number.isInteger(parent) && parent >= 0
            ? parent
            : undefined;
      const holder = under === undefined ? undefined : forest.nodes[under];
      if (holder === undefined) forest.roots.push(at);
      else holder[1].push(at);
    });
    return forest;
  }

  write(list: readonly number[]): Value {
    const out: Value[] = [];
    const emit = (at: number, parent: number | undefined): void => {
      const entry = this.nodes[at];
      if (entry === undefined) return;
      const [fields, children] = entry;
      const node: Fields = { ...Values.object(fields) };
      if (parent !== undefined) {
        const held = Values.get(out[parent], "_id");
        node["parent"] = typeof held === "string" ? held : parent;
      }
      const placed = out.length;
      out.push(node as Value);
      for (const child of children) emit(child, placed);
    };
    for (const at of list) emit(at, undefined);
    return out;
  }

  holder(node: number): number[] {
    const parent = this.nodes.findIndex(([, children]) => children.includes(node));
    return parent < 0 ? this.roots : (this.nodes[parent] as [Value, number[]])[1];
  }

  order(): number[] {
    const out: number[] = [];
    const stack = [...this.roots].reverse();
    for (;;) {
      const at = stack.pop();
      if (at === undefined) break;
      out.push(at);
      stack.push(...[...(this.nodes[at] as [Value, number[]])[1]].reverse());
    }
    return out;
  }

  within(node: number, ancestor: number): boolean {
    if (node === ancestor) return true;
    return (this.nodes[ancestor] as [Value, number[]])[1].some((child) => this.within(node, child));
  }
}
