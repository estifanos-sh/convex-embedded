import type { Value } from "convex/values";

import { EmbeddedInadmissibleError, EmbeddedInvariantError } from "../../lib/error";
import { LIMITS } from "../../lib/limits";
import { Writer as Bytes } from "../../lib/writer";
import { Hex } from "../../lib/digest";
import { Diff } from "../diff";
import { Id, type Writer } from "../id";
import { Key } from "../key";
import { type Edit, type Path, type Step, child, writePath } from "../op";
import { type Kind, Schema } from "../schema";
import { Values } from "../values";
import { Writers } from "../v2/codec";
import { Mint } from "../v2/mint";
import { Count, Mapping, Members, Register } from "./keyed";
import { List, type Overlay } from "./list";
import { type Form, type Frontier, type Op, Ops, type Row, type Side } from "./row";
import type { Placed } from "./seat";
import { NONE, PENDING, Rows, Seen } from "./rows";
import { Text } from "./text";
import { View } from "./view";
import { Work } from "./work";
import type {
  Filter,
  Fold as FoldLaw,
  Frontier as FrontierLaw,
  Pending,
  Purged,
  Ready,
  Resolved,
} from "../../../../../docs/spec/fields/merge.yaml";
import type { Mismatch } from "../../../../../docs/spec/fields/ids.yaml";
import type { Diff as DiffLaw } from "../../../../../docs/spec/fields/kinds.yaml";

type Container =
  | { readonly kind: "text"; readonly text: Text }
  | { readonly kind: "list"; readonly list: List }
  | { readonly kind: "map"; readonly map: Mapping }
  | { readonly kind: "set"; readonly set: Members }
  | { readonly kind: "count"; readonly count: Count }
  | { readonly kind: "cell"; readonly cell: Register };

export interface Held {
  readonly path: Path;
  readonly container: Container;
}

const mismatch = (what: string): never => {
  throw new EmbeddedInvariantError(`sequence: ${what}`);
};

const BEHIND = "a counter at or below its writer's last";

/** 32-bit FNV-1a: only ever compared with a sum this fold took, never written. */
const sum = (ops: readonly Op[]): number => {
  let hash = 0x811c9dc5;
  for (const byte of Ops.bytes(ops)) hash = Math.imul(hash ^ byte, 0x01000193);
  return hash >>> 0;
};

const deep = (): never => {
  throw new EmbeddedInadmissibleError("limitExceeded", {
    message: `a collaborative value nested past ${LIMITS.valueNesting} levels`,
  });
};

const slot = (path: Path): string =>
  JSON.stringify(path.map((step) => ("key" in step ? [0, step.key] : [1, step.item.key])));

const step = (a: Step, b: Step): number => {
  if ("key" in a) return "key" in b ? Values.compare(a.key, b.key) : -1;
  return "key" in b ? 1 : Id.compare(a.item, b.item);
};

/** Paths in the order Rust's derived `Ord` gives `Vec<Step>`. */
const order = (a: Path, b: Path): number => {
  for (let at = 0; at < Math.min(a.length, b.length); at++) {
    const [left, right] = [a[at], b[at]];
    if (left === undefined || right === undefined) break;
    const compared = step(left, right);
    if (compared !== 0) return compared;
  }
  return a.length - b.length;
};

const nesting = (value: Value): number => {
  let deepest = 0;
  const stack: [Value, number][] = [[value, 0]];
  for (let next = stack.pop(); next !== undefined; next = stack.pop()) {
    const [held, depth] = next;
    if (Array.isArray(held)) for (const item of held) stack.push([item, depth + 1]);
    else {
      const fields = Values.object(held);
      if (fields === undefined) continue;
      for (const item of Object.values(fields))
        if (item !== undefined) stack.push([item, depth + 1]);
    }
    deepest = Math.max(deepest, depth + 1);
  }
  return deepest;
};

const entries = (rows: Rows, register: Register, out: Bytes): void => {
  const sorted = register.entries
    .map((entry) => ({ dot: rows.dot(entry.row), entry }))
    .sort((a, b) => {
      const [[one, at], [other, bt]] = [a.dot, b.dot];
      if (one.hex !== other.hex) return one.hex < other.hex ? -1 : 1;
      return at !== bt ? at - bt : a.entry.index - b.entry.index;
    });
  for (const {
    dot: [writer, counter],
    entry,
  } of sorted) {
    out.raw(writer.bytes);
    out.count(counter);
    out.u32(entry.index);
    if (entry.value === undefined) out.byte(0);
    else {
      out.byte(1);
      out.value(entry.value);
    }
  }
};

/** {@link FoldLaw} */
export class Fold {
  readonly #rows = new Rows();
  readonly #containers = new Map<string, Held>();
  readonly #held = new Map<number, readonly Op[]>();
  readonly work = new Work();

  constructor(readonly kind: Kind) {}

  holds(writer: Writer, counter: number): boolean {
    return this.#rows.find(writer, counter) !== undefined;
  }

  get items(): number {
    let items = 0;
    for (const { container } of this.#containers.values()) {
      if (container.kind === "text") items += container.text.pos.length;
      if (container.kind === "list") items += container.list.length;
    }
    return items;
  }

  /** {@link Mismatch} */
  apply(row: Row): void {
    this.#admit(row, false);
  }

  /** {@link Pending} */
  hold(row: Row): void {
    this.#admit(row, true);
  }

  #admit(row: Row, removable: boolean): void {
    const held = this.#rows.find(row.writer, row.counter);
    if (held !== undefined) {
      if (this.#rows.meta(held).sum !== sum(row.ops)) mismatch("a row held under other ops");
      return;
    }
    if (!this.ready(row)) mismatch("a row before a row its frontier names");
    if (row.counter <= this.#rows.highest(row.writer)) mismatch(BEHIND);
    const at = this.#rows.add(row.writer, row.counter, row.stamp);
    this.#rows.meta(at).sum = sum(row.ops);
    const seen = this.#rows.knows(row.frontier, at);
    for (const [index, op] of row.ops.entries()) {
      try {
        this.#check(op);
      } catch (error) {
        for (let undo = index - 1; undo >= 0; undo--) {
          const done = row.ops[undo];
          if (done !== undefined) this.#unput(done, at, undo);
        }
        this.#rows.forget(at);
        throw error;
      }
      this.#put(op, seen, at, index);
    }
    if (removable) this.#held.set(at, row.ops);
  }

  /** {@link Ready} */
  ready(row: Row): boolean {
    return row.frontier.entries.every(
      ([writer, counter]) => writer.hex === row.writer.hex || this.#rows.highest(writer) >= counter,
    );
  }

  /** {@link Ready} */
  spend(writer: Writer, counter: number): void {
    this.#rows.spend(writer, counter);
  }

  /** {@link Resolved} */
  author(
    frontier: Frontier | undefined,
    [writer, counter]: readonly [Writer, number],
    [minter, clock]: readonly [Writer, number],
    edits: readonly Edit[],
  ): Op[] {
    if (this.holds(writer, counter)) mismatch("a record authored twice");
    if (counter <= this.#rows.highest(writer)) mismatch(BEHIND);
    const at = this.#rows.add(writer, counter, PENDING);
    const ops: Op[] = [];
    const mint = { clock };
    const seen = this.#rows.seen(frontier, at);
    this.work.excluded += seen.unknown.length;
    for (const edit of edits) {
      let op: Op;
      try {
        op = this.#resolve(edit, seen, minter, mint);
        this.#check(op);
      } catch (error) {
        for (let undo = ops.length - 1; undo >= 0; undo--) {
          const done = ops[undo];
          if (done !== undefined) this.#unput(done, at, undo);
        }
        this.#rows.forget(at);
        throw error;
      }
      this.#put(op, seen, at, ops.length);
      ops.push(op);
    }
    this.#rows.meta(at).sum = sum(ops);
    this.#held.set(at, ops);
    return ops;
  }

  /** {@link DiffLaw} */
  write(
    frontier: Frontier | undefined,
    dot: readonly [Writer, number],
    mint: readonly [Writer, number],
    written: Value,
  ): Op[] {
    const seen = this.#rows.seen(frontier, NONE);
    const view = new View(this.kind, this.#rows, this.#containers, slot, seen, this.work);
    const edits = Mint.renumber(Diff.edits(view, written, mint[0], mint[1]), mint[0], mint[1]);
    return this.author(frontier, dot, mint, edits);
  }

  /** {@link Pending} */
  settle(writer: Writer, counter: number, stamp: number): void {
    const at = this.#rows.find(writer, counter);
    if (at === undefined) return mismatch("a row settled that is not held");
    const ops = this.#held.get(at);
    if (ops === undefined) return mismatch("a row settled that is not pending");
    this.#held.delete(at);
    const landing: (() => void)[] = [];
    const listed = new Set<string>();
    for (const op of ops) this.#lift(op, at, landing, listed);
    this.#rows.restamp(at, stamp);
    for (const land of landing) land();
  }

  #lift(op: Op, row: number, landing: (() => void)[], listed: Set<string>): void {
    const rows = this.#rows;
    const work = this.work;
    const form = op.form;
    const entries = (register: Register | undefined): void => {
      if (register === undefined) return;
      const taken = register.take(rows, row);
      landing.push(() => register.put(rows, taken));
    };
    if (form.kind === "place")
      for (const [offset, value] of form.values.entries()) {
        const fields = Values.object(value);
        if (fields === undefined) continue;
        const held = this.#containers.get(slot(child(op.path, { item: form.first.add(offset) })));
        if (held?.container.kind === "map")
          for (const key of Object.keys(fields)) entries(held.container.map.keys.get(key));
      }
    const key = slot(op.path);
    const container = this.#containers.get(key)?.container;
    if (container === undefined) return;
    switch (form.kind) {
      case "assign":
      case "unset":
        if (container.kind === "map") entries(container.map.keys.get(form.key));
        return;
      case "add":
      case "remove":
        if (container.kind === "set") entries(container.set.keys.get(Key.text(form.value)));
        return;
      case "cell":
      case "clear":
        if (container.kind === "cell") entries(container.cell);
        return;
      case "count":
        if (container.kind === "count") {
          const { count } = container;
          const taken = count.take(rows, row);
          landing.push(() => count.put(rows, taken));
        }
        return;
      case "mark":
        if (container.kind === "text") {
          const { text } = container;
          const taken = text.lift(rows, row, form.first, form.last, work);
          landing.push(() => text.land(rows, taken));
        }
        return;
      case "place":
      case "move":
        if (container.kind === "list" && !listed.has(key)) {
          listed.add(key);
          const { list } = container;
          const span = list.span(rows, row);
          landing.push(() => list.restamp(rows, row, span, work));
        }
        return;
      default:
    }
  }

  /** {@link FrontierLaw} */
  frontier(): Frontier {
    return this.#rows.frontier();
  }

  /** {@link Purged} */
  purge(floor: Frontier): void {
    const rows = this.#rows;
    const covered = (row: number): boolean => rows.covered(row, floor);
    for (const { container } of this.#containers.values())
      switch (container.kind) {
        case "text":
          container.text.purge(covered);
          break;
        case "list":
          container.list.purge(rows, covered);
          break;
        case "map":
          for (const register of container.map.keys.values()) register.purge(covered);
          break;
        case "set":
          for (const register of container.set.keys.values()) register.purge(covered);
          break;
        case "count":
          container.count.purge(covered);
          break;
        case "cell":
          container.cell.purge(covered);
          break;
      }
  }

  /** {@link Pending} */
  remove(writer: Writer, counter: number): void {
    const at = this.#rows.find(writer, counter);
    if (at === undefined) return;
    const ops = this.#held.get(at);
    if (ops === undefined) return mismatch("a row removed that was applied for good");
    this.#held.delete(at);
    for (let undo = ops.length - 1; undo >= 0; undo--) {
      const op = ops[undo];
      if (op !== undefined && !this.#unput(op, at, undo))
        mismatch("a row removed under a row still held");
    }
    this.#rows.forget(at);
  }

  /** {@link Filter} */
  value(frontier: Frontier | undefined): Value {
    const seen = frontier === undefined ? Seen.all() : this.#rows.seen(frontier, NONE);
    const value = this.#render(seen, this.kind, [], 0) ?? null;
    if (nesting(value) > LIMITS.valueNesting) deep();
    return value;
  }

  #list(path: Path): List | undefined {
    const held = this.#containers.get(slot(path))?.container;
    return held?.kind === "list" ? held.list : undefined;
  }

  #text(path: Path): Text | undefined {
    const held = this.#containers.get(slot(path))?.container;
    return held?.kind === "text" ? held.text : undefined;
  }

  #check(op: Op): void {
    const kind = Schema.at(this.kind, op.path) ?? mismatch("a path the schema does not declare");
    for (const [at, held] of op.path.entries())
      if ("item" in held && this.#list(op.path.slice(0, at))?.items.has(held.item.key) !== true)
        mismatch("an item its list does not hold");
    const text = this.#text(op.path);
    const list = this.#list(op.path);
    const holds = (id: Id): boolean => text?.holds(id) === true;
    const fresh = (first: Id, length: number): boolean => {
      if (first.clock + Math.max(length, 1) - 1 > Number.MAX_SAFE_INTEGER) return false;
      for (let offset = 0; offset < length; offset++) {
        const id = first.add(offset);
        if (holds(id) || (list !== undefined && !list.fresh(id))) return false;
      }
      return true;
    };
    const item = (id: Id): boolean => list?.items.has(id.key) === true;
    const tree = kind.kind === "tree";
    const key = (parent: Id | undefined, origin: Id | undefined): boolean =>
      origin === undefined || list?.holdsKey(parent, origin) === true;
    const placed = (
      parent: Id | undefined,
      [left, right]: readonly [Id | undefined, Id | undefined],
      side: Side,
    ): boolean =>
      (parent === undefined || (tree && item(parent))) &&
      (side === "right" || right !== undefined) &&
      key(parent, left) &&
      key(parent, right);
    const form: Form = op.form;
    const texts = kind.kind === "text" || kind.kind === "rich";
    const lists = kind.kind === "list" || kind.kind === "tree";
    let fits = false;
    switch (form.kind) {
      case "insert":
        fits =
          texts &&
          form.text.length > 0 &&
          fresh(form.first, Array.from(form.text).length) &&
          (form.side === "right" || form.right !== undefined) &&
          (form.left === undefined || holds(form.left)) &&
          (form.right === undefined || holds(form.right));
        break;
      case "delete":
        fits = texts && holds(form.first) && holds(form.last);
        break;
      case "mark":
        fits = kind.kind === "rich" && holds(form.first) && holds(form.last);
        break;
      case "place":
        fits =
          lists &&
          form.values.length > 0 &&
          fresh(form.first, form.values.length) &&
          placed(form.parent, [form.left, form.right], form.side) &&
          (Schema.item(kind)?.kind === "value" ||
            form.values.every((value) => Values.object(value) !== undefined));
        break;
      case "move":
        fits =
          lists &&
          item(form.item) &&
          fresh(form.key, 1) &&
          placed(form.parent, [form.left, form.right], form.side);
        break;
      case "retract":
        fits = lists && form.items.length > 0 && form.items.every(item);
        break;
      case "assign":
      case "unset":
        fits = kind.kind === "map" && Schema.field(kind, form.key) === undefined;
        break;
      case "add":
      case "remove":
        fits = kind.kind === "set";
        break;
      case "count":
        fits = kind.kind === "count" && Number.isSafeInteger(form.diff);
        break;
      case "cell":
      case "clear":
        fits = kind.kind === "cell";
        break;
    }
    if (!fits) mismatch("an op whose ids or kind the field does not hold");
  }

  #container(path: Path): Container {
    const key = slot(path);
    const held = this.#containers.get(key);
    if (held !== undefined) return held.container;
    const kind = Schema.at(this.kind, path)?.kind;
    const container: Container =
      kind === "text" || kind === "rich"
        ? { kind: "text", text: new Text() }
        : kind === "list" || kind === "tree"
          ? { kind: "list", list: new List(kind === "tree") }
          : kind === "set"
            ? { kind: "set", set: new Members() }
            : kind === "count"
              ? { kind: "count", count: new Count() }
              : kind === "cell"
                ? { kind: "cell", cell: new Register() }
                : { kind: "map", map: new Mapping() };
    this.#containers.set(key, { path, container });
    return container;
  }

  #put(op: Op, seen: Seen, row: number, index: number): void {
    const at = Schema.at(this.kind, op.path);
    const plain = (at === undefined ? undefined : Schema.item(at))?.kind === "value";
    const form = op.form;
    if (form.kind === "place" && !plain)
      for (const [offset, value] of form.values.entries()) {
        const fields = Values.object(value);
        if (fields === undefined) continue;
        const held = this.#container(child(op.path, { item: form.first.add(offset) }));
        if (held.kind !== "map") continue;
        for (const [key, field] of Object.entries(fields))
          if (field !== undefined) held.map.register(key).push(this.#rows, row, index, field);
      }
    const container = this.#container(op.path);
    const work = this.work;
    const rows = this.#rows;
    switch (form.kind) {
      case "insert":
        if (container.kind === "text")
          container.text.insert(
            [form.left, form.right, form.side],
            form.first,
            form.text,
            row,
            work,
          );
        return;
      case "delete":
        if (container.kind === "text")
          container.text.delete(rows, seen, form.first, form.last, row, work);
        return;
      case "mark":
        if (container.kind === "text")
          container.text.mark(
            rows,
            seen,
            [form.first, form.last],
            form.key,
            form.value,
            [row, index],
            work,
          );
        return;
      case "place":
        if (container.kind === "list")
          container.list.place(
            rows,
            [form.parent, form.left, form.right, form.side],
            form.first,
            form.values.map(
              (value, offset) => [form.first.add(offset), true, plain ? value : undefined] as const,
            ),
            [row, index],
            work,
          );
        return;
      case "move":
        if (container.kind === "list")
          container.list.place(
            rows,
            [form.parent, form.left, form.right, form.side],
            form.key,
            [[form.item, false, undefined]],
            [row, index],
            work,
          );
        return;
      case "retract":
        if (container.kind === "list") container.list.retract(form.items, row, work);
        return;
      case "assign":
        if (container.kind === "map")
          container.map.register(form.key).push(rows, row, index, form.value);
        return;
      case "unset":
        if (container.kind === "map")
          container.map.register(form.key).push(rows, row, index, undefined);
        return;
      case "add":
        if (container.kind === "set")
          container.set.member(form.value).push(rows, row, index, form.value);
        return;
      case "remove":
        if (container.kind === "set")
          container.set.member(form.value).push(rows, row, index, undefined);
        return;
      case "count":
        if (container.kind === "count") container.count.push(rows, row, index, form.diff);
        return;
      case "cell":
        if (container.kind === "cell") container.cell.push(rows, row, index, form.value);
        return;
      case "clear":
        if (container.kind === "cell") container.cell.push(rows, row, index, undefined);
        return;
    }
  }

  #unput(op: Op, row: number, index: number): boolean {
    const form = op.form;
    const rows = this.#rows;
    if (form.kind === "place")
      for (let offset = 0; offset < form.values.length; offset++) {
        const path = child(op.path, { item: form.first.add(offset) });
        const held = this.#containers.get(slot(path))?.container;
        if (held?.kind === "map")
          for (const [key, register] of held.map.keys) {
            register.drop(rows, row, index);
            if (register.empty) held.map.keys.delete(key);
          }
        this.#vacate(path);
      }
    const container = this.#containers.get(slot(op.path))?.container;
    if (container === undefined) return true;
    const work = this.work;
    let undone = true;
    switch (form.kind) {
      case "insert":
        if (container.kind === "text")
          undone = container.text.uninsert(form.first, Array.from(form.text).length, row, work);
        break;
      case "delete":
        if (container.kind === "text") container.text.undelete(form.first, form.last, row, work);
        break;
      case "mark":
        if (container.kind === "text")
          container.text.unmark(rows, form.first, form.last, [row, index], work);
        break;
      case "place":
        if (container.kind === "list")
          for (let offset = form.values.length - 1; offset >= 0 && undone; offset--)
            undone = container.list.unplace(
              this.#rows,
              form.first.add(offset),
              [row, index],
              true,
              work,
            );
        break;
      case "move":
        if (container.kind === "list")
          undone = container.list.unplace(this.#rows, form.key, [row, index], false, work);
        break;
      case "retract":
        if (container.kind === "list") container.list.unretract(form.items, row, work);
        break;
      case "assign":
      case "unset":
        if (container.kind === "map") container.map.drop(rows, form.key, row, index);
        break;
      case "add":
      case "remove":
        if (container.kind === "set") container.set.drop(rows, form.value, row, index);
        break;
      case "count":
        if (container.kind === "count") container.count.drop(rows, row, index);
        break;
      case "cell":
      case "clear":
        if (container.kind === "cell") container.cell.drop(rows, row, index);
        break;
    }
    this.#vacate(op.path);
    return undone;
  }

  #vacate(path: Path): void {
    const key = slot(path);
    const held = this.#containers.get(key)?.container;
    if (held === undefined) return;
    const empty =
      held.kind === "text"
        ? held.text.pos.length === 0
        : held.kind === "list"
          ? held.list.length === 0 && held.list.items.size === 0
          : held.kind === "map"
            ? held.map.keys.size === 0
            : held.kind === "set"
              ? held.set.keys.size === 0
              : held.kind === "count"
                ? held.count.empty
                : held.cell.empty;
    if (empty) this.#containers.delete(key);
  }

  #resolve(edit: Edit, seen: Seen, minter: Writer, mint: { clock: number }): Op {
    const held = this.#containers.get(slot(edit.path))?.container;
    const text = held?.kind === "text" ? held.text : undefined;
    const list = held?.kind === "list" ? held.list : undefined;
    const rows = this.#rows;
    const work = this.work;
    const missing = (): never => mismatch("an edit past what its view holds");
    const scalar = (rank: number): Id => {
      if (rank < 0 || text === undefined) return missing();
      const node = text.at(rows, seen, rank, work);
      return node === undefined ? missing() : text.id(node);
    };
    const minted = (length: number): Id => {
      const first = new Id(minter, mint.clock);
      mint.clock += length;
      return first;
    };
    const change = edit.change;
    let form: Form;
    switch (change.kind) {
      case "insert": {
        const [left, right, side] =
          text === undefined
            ? change.rank === 0
              ? ([undefined, undefined, "right"] as const)
              : missing()
            : (text.origin(rows, seen, change.rank, work) ?? missing());
        form = {
          kind: "insert",
          left,
          right,
          side,
          first: minted(Array.from(change.text).length),
          text: change.text,
        };
        break;
      }
      case "delete":
        form = {
          kind: "delete",
          first: scalar(change.rank),
          last: scalar(change.rank + change.len - 1),
        };
        break;
      case "mark":
        form = {
          kind: "mark",
          first: scalar(change.from),
          last: scalar(change.to - 1),
          key: change.key,
          value: change.value,
        };
        break;
      case "place": {
        const [left, right, side] =
          list === undefined
            ? change.rank === 0
              ? ([undefined, undefined, "right"] as const)
              : missing()
            : (list.origin(rows, seen, [change.parent, change.rank, undefined], work) ?? missing());
        form = {
          kind: "place",
          parent: change.parent,
          left,
          right,
          side,
          first: minted(change.values.length),
          values: change.values,
        };
        break;
      }
      case "retract":
        form = { kind: "retract", items: [change.id] };
        break;
      case "move": {
        const [left, right, side] =
          list?.origin(rows, seen, [change.to, change.rank, change.id], work) ?? missing();
        form = {
          kind: "move",
          item: change.id,
          key: minted(1),
          parent: change.to,
          left,
          right,
          side,
        };
        break;
      }
      case "assign":
        form = { kind: "assign", key: change.key, value: change.value };
        break;
      case "unset":
        form = { kind: "unset", key: change.key };
        break;
      case "add":
        form = { kind: "add", value: change.value };
        break;
      case "remove":
        form = { kind: "remove", value: change.value };
        break;
      case "count":
        form = { kind: "count", diff: change.delta };
        break;
      case "cell":
        form = { kind: "cell", value: change.value };
        break;
      case "clear":
        form = { kind: "clear" };
        break;
    }
    return { path: edit.path, form };
  }

  walk(path: Path, parent: Id | undefined): Placed[] {
    const held = this.#containers.get(slot(path))?.container;
    if (held?.kind === "text") return held.text.pos.placed;
    return held?.kind === "list" ? held.list.placed(parent) : [];
  }

  get slots(): readonly [number, number, number, number] {
    const [rows, live] = this.#rows.slots;
    let [nodes, held] = [0, 0];
    for (const { container } of this.#containers.values()) {
      const [all, used] =
        container.kind === "text"
          ? container.text.pos.slots
          : container.kind === "list"
            ? container.list.slots
            : [0, 0];
      nodes += all;
      held += used;
    }
    return [nodes, held, rows, live];
  }

  #sorted(): Held[] {
    return [...this.#containers.values()].sort((a, b) => order(a.path, b.path));
  }

  shape(): Uint8Array {
    const rows = this.#rows;
    const dot = (out: Bytes, row: number): void => {
      const [writer, counter] = rows.dot(row);
      out.raw(writer.bytes);
      out.count(counter);
    };
    return Bytes.encode((out) => {
      for (const { path, container } of this.#sorted()) {
        writePath(out, path, new Writers());
        out.bytes(
          Bytes.encode((piece) => {
            switch (container.kind) {
              case "text":
                container.text.shape(rows, piece, dot);
                return;
              case "list":
                container.list.shape(rows, piece, dot);
                return;
              case "map":
                for (const [key, register] of container.map.sorted) {
                  piece.str(key);
                  entries(rows, register, piece);
                }
                return;
              case "set":
                for (const [key, register] of container.set.sorted) {
                  piece.bytes(Hex.decode(key) ?? mismatch("a member's key"));
                  entries(rows, register, piece);
                }
                return;
              case "cell":
                entries(rows, container.cell, piece);
                return;
              case "count": {
                const sorted = container.count.entries
                  .map(([row, at, diff]) => [rows.dot(row), at, diff] as const)
                  .sort(([[one, ac], ai], [[other, bc], bi]) =>
                    one.hex !== other.hex ? (one.hex < other.hex ? -1 : 1) : ac - bc || ai - bi,
                  );
                for (const [[writer, counter], at, diff] of sorted) {
                  piece.raw(writer.bytes);
                  piece.count(counter);
                  piece.u32(at);
                  piece.i64(diff);
                }
                return;
              }
            }
          }),
        );
      }
    });
  }

  #render(seen: Seen, kind: Kind, path: Step[], depth: number): Value | undefined {
    if (depth > LIMITS.valueNesting) deep();
    const held = this.#containers.get(slot(path))?.container;
    const rows = this.#rows;
    switch (kind.kind) {
      case "text":
      case "rich":
        return (held?.kind === "text" ? held.text : new Text()).value(
          rows,
          seen,
          kind.kind === "rich",
          this.work,
        );
      case "count":
        return held?.kind === "count" ? held.count.value(rows, seen, this.work) : 0;
      case "cell": {
        const value = held?.kind === "cell" ? held.cell.value(rows, seen, this.work) : undefined;
        return value ?? (path.length === 0 ? null : undefined);
      }
      case "set":
        return held?.kind === "set" ? held.set.members(rows, seen, this.work) : [];
      case "map": {
        const out: { [key: string]: Value } = {};
        if (held?.kind === "map") held.map.plain(rows, seen, this.work, out);
        for (const [name, nested] of kind.fields) {
          path.push({ key: name });
          const value = this.#render(seen, nested, path, depth + 1);
          path.pop();
          if (value !== undefined) out[name] = value;
        }
        return out;
      }
      case "list":
      case "tree": {
        if (held?.kind !== "list") return [];
        const overlay = held.list.overlay(rows, seen, this.work);
        return this.#items(
          seen,
          [held.list, kind.item],
          overlay,
          new Map(),
          path,
          undefined,
          depth + 1,
        );
      }
      case "value":
        return null;
    }
  }

  #items(
    seen: Seen,
    [list, each]: readonly [List, Kind],
    overlay: Overlay,
    memo: Map<string, boolean>,
    path: Step[],
    parent: Id | undefined,
    depth: number,
  ): Value[] {
    if (depth > LIMITS.valueNesting) deep();
    const ids: Id[] = [];
    list.rendered(this.#rows, seen, overlay, parent, memo, this.work, (item) => {
      ids.push(item);
      return true;
    });
    const out: Value[] = [];
    for (const id of ids) {
      if (each.kind === "value") {
        out.push(list.items.get(id.key)?.[1].value ?? null);
        continue;
      }
      path.push({ item: id });
      const rendered = this.#render(seen, each, path, depth + 1);
      path.pop();
      const value = rendered ?? null;
      const children = list.tree
        ? this.#items(seen, [list, each], overlay, memo, path, id, depth + 2)
        : undefined;
      const fields = Values.object(value);
      if (fields === undefined) {
        out.push(value);
        continue;
      }
      const object: { [key: string]: Value } = {};
      for (const [key, field] of Object.entries(fields))
        if (field !== undefined) object[key] = field;
      object._id = id.text;
      if (children !== undefined) object.children = children;
      out.push(object);
    }
    return out;
  }
}
