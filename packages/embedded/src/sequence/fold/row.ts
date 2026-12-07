import { compare } from "../../lib/compare";
import type { Value } from "convex/values";

import { EmbeddedInvariantError } from "../../lib/error";
import { Reader } from "../../lib/reader";
import { Writer as Bytes } from "../../lib/writer";
import { type Id, WRITER, Writer } from "../id";
import { type Path, readPath, writePath } from "../op";
import { Codec, Writers } from "../codec";
import { Values } from "../values";
import type {
  Floor,
  Frontier as FrontierLaw,
  Merged,
  Named,
  Row as RowLaw,
} from "../../../../../docs/spec/fields/merge.yaml";
import type { Spelled } from "../../../../../docs/spec/fields/log.yaml";
import type { Origins } from "../../../../../docs/spec/fields/conflicts.yaml";
import type { Counter } from "../../../../../docs/spec/fields/ids.yaml";

/** {@link Origins} */
export type Side = "left" | "right";

export type Form =
  | {
      readonly kind: "insert";
      readonly left: Id | undefined;
      readonly right: Id | undefined;
      readonly side: Side;
      readonly first: Id;
      readonly text: string;
    }
  | { readonly kind: "delete"; readonly first: Id; readonly last: Id }
  | {
      readonly kind: "mark";
      readonly first: Id;
      readonly last: Id;
      readonly key: string;
      readonly value: Value | undefined;
    }
  | {
      readonly kind: "place";
      readonly parent: Id | undefined;
      readonly left: Id | undefined;
      readonly right: Id | undefined;
      readonly side: Side;
      readonly first: Id;
      readonly values: readonly Value[];
    }
  | {
      readonly kind: "move";
      readonly item: Id;
      readonly key: Id;
      readonly parent: Id | undefined;
      readonly left: Id | undefined;
      readonly right: Id | undefined;
      readonly side: Side;
    }
  | { readonly kind: "retract"; readonly items: readonly Id[] }
  | { readonly kind: "assign"; readonly key: string; readonly value: Value }
  | { readonly kind: "unset"; readonly key: string }
  | { readonly kind: "add"; readonly value: Value }
  | { readonly kind: "remove"; readonly value: Value }
  | { readonly kind: "count"; readonly diff: number }
  | { readonly kind: "cell"; readonly value: Value }
  | { readonly kind: "clear" };

export interface Op {
  readonly path: Path;
  readonly form: Form;
}

const TAGS = {
  insert: 0x01,
  delete: 0x02,
  mark: 0x03,
  place: 0x04,
  move: 0x05,
  retract: 0x06,
  assign: 0x08,
  unset: 0x09,
  add: 0x0a,
  remove: 0x0b,
  count: 0x0c,
  cell: 0x0d,
  clear: 0x0e,
} as const;

/** {@link FrontierLaw} */
export class Frontier {
  readonly #known: [Writer, number][] = [];

  constructor(known: readonly (readonly [Writer, number])[] = []) {
    const sorted = [...known].sort(([a], [b]) => compare(a.hex, b.hex));
    for (const [writer, counter] of sorted) {
      const last = this.#known.at(-1);
      if (last !== undefined && last[0].hex === writer.hex) last[1] = Math.max(last[1], counter);
      else this.#known.push([writer, counter]);
    }
    for (let at = this.#known.length - 1; at >= 0; at--)
      if (this.#known[at]?.[1] === 0) this.#known.splice(at, 1);
  }

  #find(writer: Writer): number {
    let [low, high] = [0, this.#known.length];
    while (low < high) {
      const middle = (low + high) >>> 1;
      const held = this.#known[middle]?.[0].hex ?? "";
      if (held < writer.hex) low = middle + 1;
      else high = middle;
    }
    return low;
  }

  get(writer: Writer): number {
    const held = this.#known[this.#find(writer)];
    return held !== undefined && held[0].hex === writer.hex ? held[1] : 0;
  }

  get entries(): readonly (readonly [Writer, number])[] {
    return this.#known;
  }

  equals(other: Frontier): boolean {
    return (
      this.#known.length === other.#known.length &&
      this.#known.every(
        ([writer, counter], at) =>
          other.#known[at]?.[0].hex === writer.hex && other.#known[at]?.[1] === counter,
      )
    );
  }

  /** {@link Floor} */
  static meet(frontiers: readonly Frontier[]): Frontier {
    const [first, ...rest] = frontiers;
    if (first === undefined) return new Frontier();
    return new Frontier(
      first.entries.map(
        ([writer, counter]) =>
          [
            writer,
            rest.reduce((low, frontier) => Math.min(low, frontier.get(writer)), counter),
          ] as const,
      ),
    );
  }

  raise(writer: Writer, counter: number): void {
    const at = this.#find(writer);
    const held = this.#known[at];
    if (held !== undefined && held[0].hex === writer.hex) held[1] = Math.max(held[1], counter);
    else if (counter > 0) this.#known.splice(at, 0, [writer, counter]);
  }
}

export class Ops {
  static anchor(side: Side, left: Id | undefined, right: Id | undefined): Id | undefined {
    return side === "left" ? right : left;
  }

  static minted(op: Op): number {
    const form = op.form;
    if (form.kind === "insert") return Array.from(form.text).length;
    if (form.kind === "place") return form.values.length;
    return form.kind === "move" ? 1 : 0;
  }

  static mints(op: Op, each: (id: Id) => void): void {
    const run = Ops.run(op);
    if (run === undefined) return;
    for (let offset = 0; offset <= run[1].clock - run[0].clock; offset++) each(run[0].add(offset));
  }

  /** The first and last ids `op` mints: {@link Counter}. */
  static run(op: Op): readonly [Id, Id] | undefined {
    const form = op.form;
    const first =
      form.kind === "move"
        ? form.key
        : form.kind === "insert" || form.kind === "place"
          ? form.first
          : undefined;
    const length = Ops.minted(op);
    return first === undefined || length === 0 ? undefined : [first, first.add(length - 1)];
  }

  static names(op: Op, each: (id: Id, seated: boolean) => void): void {
    for (const step of op.path) if ("item" in step) each(step.item, false);
    const form = op.form;
    const some = (id: Id | undefined, seated: boolean): void => {
      if (id !== undefined) each(id, seated);
    };
    switch (form.kind) {
      case "insert":
        some(form.left, true);
        some(form.right, true);
        return;
      case "delete":
      case "mark":
        each(form.first, true);
        each(form.last, true);
        return;
      case "place":
        some(form.parent, false);
        some(form.left, true);
        some(form.right, true);
        return;
      case "move":
        each(form.item, false);
        some(form.parent, false);
        some(form.left, true);
        some(form.right, true);
        return;
      case "retract":
        for (const item of form.items) each(item, false);
        return;
      default:
    }
  }

  static sameMint(a: Op, b: Op): boolean {
    const [left, right] = [a.form, b.form];
    const ids = (x: Id | undefined, y: Id | undefined): boolean =>
      x === undefined ? y === undefined : x.equals(y);
    if (!Ops.samePath(a, b)) return false;
    if (left.kind === "insert" && right.kind === "insert")
      return left.first.equals(right.first) && left.text === right.text;
    if (left.kind === "place" && right.kind === "place")
      return (
        ids(left.parent, right.parent) &&
        left.first.equals(right.first) &&
        left.values.length === right.values.length &&
        left.values.every((value, at) => {
          const other = right.values[at];
          return other !== undefined && Values.equal(value, other);
        })
      );
    if (left.kind === "move" && right.kind === "move")
      return (
        left.item.equals(right.item) && left.key.equals(right.key) && ids(left.parent, right.parent)
      );
    return false;
  }

  static samePath(a: Op, b: Op): boolean {
    return (
      a.path.length === b.path.length &&
      a.path.every((step, at) => {
        const other = b.path[at];
        if (other === undefined) return false;
        if ("key" in step) return "key" in other && step.key === other.key;
        return "item" in other && step.item.equals(other.item);
      })
    );
  }

  static same(a: Op, b: Op): boolean {
    const [left, right] = [Ops.bytes([a]), Ops.bytes([b])];
    return left.length === right.length && left.every((byte, at) => byte === right[at]);
  }

  static ranged(op: Op): boolean {
    return op.form.kind === "delete" || op.form.kind === "mark";
  }

  static parent(op: Op): Id | undefined {
    return op.form.kind === "place" || op.form.kind === "move" ? op.form.parent : undefined;
  }

  static write(op: Op, out: Bytes, ids: Writers): void {
    writePath(out, op.path, ids);
    const form = op.form;
    out.byte(TAGS[form.kind]);
    const side = (side: Side): void => out.byte(side === "left" ? 0 : 1);
    switch (form.kind) {
      case "insert":
        ids.optId(out, form.left);
        ids.optId(out, form.right);
        side(form.side);
        ids.id(out, form.first);
        out.str(form.text);
        return;
      case "delete":
        ids.id(out, form.first);
        ids.id(out, form.last);
        return;
      case "mark":
        ids.id(out, form.first);
        ids.id(out, form.last);
        out.str(form.key);
        Codec.optValue(out, form.value);
        return;
      case "place":
        ids.optId(out, form.parent);
        ids.optId(out, form.left);
        ids.optId(out, form.right);
        side(form.side);
        ids.id(out, form.first);
        out.count(form.values.length);
        for (const value of form.values) out.value(value);
        return;
      case "move":
        ids.id(out, form.item);
        ids.id(out, form.key);
        ids.optId(out, form.parent);
        ids.optId(out, form.left);
        ids.optId(out, form.right);
        side(form.side);
        return;
      case "retract":
        out.count(form.items.length);
        for (const item of form.items) ids.id(out, item);
        return;
      case "assign":
        out.str(form.key);
        out.value(form.value);
        return;
      case "unset":
        out.str(form.key);
        return;
      case "add":
      case "remove":
      case "cell":
        out.value(form.value);
        return;
      case "count":
        out.i64(form.diff);
        return;
      case "clear":
        return;
    }
  }

  static read(reader: Reader, ids: Writers): Op {
    const path = readPath(reader, ids);
    const side = (): Side => (reader.tag(2) === 0 ? "left" : "right");
    const tag = reader.byte();
    switch (tag) {
      case TAGS.insert:
        return {
          path,
          form: {
            kind: "insert",
            left: ids.readOptId(reader),
            right: ids.readOptId(reader),
            side: side(),
            first: ids.readId(reader),
            text: reader.str(),
          },
        };
      case TAGS.delete:
        return {
          path,
          form: { kind: "delete", first: ids.readId(reader), last: ids.readId(reader) },
        };
      case TAGS.mark:
        return {
          path,
          form: {
            kind: "mark",
            first: ids.readId(reader),
            last: ids.readId(reader),
            key: reader.str(),
            value: Codec.readOptValue(reader),
          },
        };
      case TAGS.place: {
        const parent = ids.readOptId(reader);
        const left = ids.readOptId(reader);
        const right = ids.readOptId(reader);
        const placed = side();
        const first = ids.readId(reader);
        const count = reader.count();
        const values: Value[] = [];
        for (let at = 0; at < count; at++) values.push(reader.value());
        return { path, form: { kind: "place", parent, left, right, side: placed, first, values } };
      }
      case TAGS.move:
        return {
          path,
          form: {
            kind: "move",
            item: ids.readId(reader),
            key: ids.readId(reader),
            parent: ids.readOptId(reader),
            left: ids.readOptId(reader),
            right: ids.readOptId(reader),
            side: side(),
          },
        };
      case TAGS.retract: {
        const count = reader.count();
        const items: Id[] = [];
        for (let at = 0; at < count; at++) items.push(ids.readId(reader));
        return { path, form: { kind: "retract", items } };
      }
      case TAGS.assign:
        return { path, form: { kind: "assign", key: reader.str(), value: reader.value() } };
      case TAGS.unset:
        return { path, form: { kind: "unset", key: reader.str() } };
      case TAGS.add:
        return { path, form: { kind: "add", value: reader.value() } };
      case TAGS.remove:
        return { path, form: { kind: "remove", value: reader.value() } };
      case TAGS.count: {
        const diff = reader.i64();
        return Number.isSafeInteger(diff)
          ? { path, form: { kind: "count", diff } }
          : reader.refuse("a count's difference within a safe integer");
      }
      case TAGS.cell:
        return { path, form: { kind: "cell", value: reader.value() } };
      case TAGS.clear:
        return { path, form: { kind: "clear" } };
      default:
        return reader.refuse("an op");
    }
  }

  /** {@link Merged} */
  static bytes(ops: readonly Op[]): Uint8Array {
    return Bytes.encode((out) => {
      const ids = new Writers();
      out.count(ops.length);
      for (const op of ops) Ops.write(op, out, ids);
    });
  }
}

/** {@link RowLaw} */
export class Row {
  constructor(
    readonly writer: Writer,
    readonly counter: number,
    readonly stamp: number,
    readonly frontier: Frontier,
    readonly ops: readonly Op[],
  ) {}

  encode(): Uint8Array {
    return Bytes.encode((out) => {
      const ids = new Writers();
      const counter = (held: number): void => {
        if (!Number.isSafeInteger(held) || held < 0)
          throw new EmbeddedInvariantError("sequence: a row's counter outside a safe integer");
        out.count(held);
      };
      out.raw(this.writer.bytes);
      counter(this.counter);
      counter(this.stamp);
      out.count(this.frontier.entries.length);
      for (const [writer, highest] of this.frontier.entries) {
        ids.writer(out, writer);
        counter(highest);
      }
      out.count(this.ops.length);
      for (const op of this.ops) Ops.write(op, out, ids);
    });
  }

  /** This row spelled against `base`, its writer's last logged row: {@link Named}. */
  spell(base: Row | undefined): Uint8Array {
    return Row.spelled(this.lead(base), this.encode());
  }

  /** {@link Row.spell}'s bytes before its ops, which its whole encoding ends with alike
   * ({@link Spelled}). */
  lead(base: Row | undefined): Uint8Array {
    const stands =
      base !== undefined && base.counter > 0 && base.counter < this.counter ? base : undefined;
    const entries = stands?.frontier.entries ?? [];
    const prior = (writer: Writer): number => {
      const held = stands?.frontier.get(writer) ?? 0;
      return writer.hex === this.writer.hex ? Math.max(held, stands?.counter ?? 0) : held;
    };
    const raised = this.frontier.entries.filter(([writer, known]) => known > prior(writer));
    return Bytes.encode((out) => {
      out.raw(this.writer.bytes);
      out.count(this.counter);
      out.count(stands === undefined ? 0 : this.counter - stands.counter);
      out.i64(this.stamp - (stands?.stamp ?? 0));
      out.count(raised.length);
      const places = new Map(entries.map(([writer], at) => [writer.hex, at + 1]));
      for (const [writer, known] of raised) {
        const place = places.get(writer.hex);
        if (place === undefined) {
          out.count(0);
          out.raw(writer.bytes);
        } else out.count(place);
        out.count(known);
      }
    });
  }

  /** The named spelling whose {@link Row.lead} is `lead` of the row `whole` encodes: both name the
   * frontier's writers first in writer order, so the ops' bytes past them are one. */
  static spelled(this: void, lead: Uint8Array, whole: Uint8Array): Uint8Array {
    const reader = new Reader(whole);
    const ids = new Writers();
    reader.take(WRITER);
    Codec.number(reader, "a u64 within a safe integer");
    Codec.number(reader, "a u64 within a safe integer");
    const count = reader.count();
    for (let at = 0; at < count; at++) {
      ids.readWriter(reader);
      Codec.number(reader, "a u64 within a safe integer");
    }
    const ops = reader.rest;
    const out = new Uint8Array(lead.length + ops.length);
    out.set(lead);
    out.set(ops, lead.length);
    return out;
  }

  /** A row {@link Row.spell} spelled, read against `base`, its writer's last logged row: undefined
   * where it stands on another row than `base` ({@link Named}). `crates/sequence/src/fold/row.rs`
   * `named` reads the same bytes. */
  static named(this: void, bytes: Uint8Array, base: Row | undefined): Row | undefined {
    const reader = new Reader(bytes);
    const writer = new Writer(reader.take(WRITER).slice());
    const counter = Codec.number(reader, "a u64 within a safe integer");
    const below = Codec.number(reader, "a u64 within a safe integer");
    if (below !== 0) {
      if (below >= counter) reader.refuse("a base below its row");
      if (base === undefined || base.counter !== counter - below) return undefined;
    }
    const stands = below === 0 ? undefined : base;
    const stamp = (stands?.stamp ?? 0) + reader.i64();
    if (!Number.isSafeInteger(stamp) || stamp < 0) reader.refuse("a stamp within a safe integer");
    const entries = stands?.frontier.entries ?? [];
    const frontier = new Frontier(entries);
    if (stands !== undefined) frontier.raise(writer, stands.counter);
    const count = reader.count();
    let last: Writer | undefined;
    for (let at = 0; at < count; at++) {
      const place = Codec.number(reader, "a writer its base names");
      const named =
        place === 0
          ? new Writer(reader.take(WRITER).slice())
          : (entries[place - 1]?.[0] ?? reader.refuse("a writer its base names"));
      const raised = Codec.number(reader, "a u64 within a safe integer");
      if ((last !== undefined && last.hex >= named.hex) || raised <= frontier.get(named))
        reader.refuse("a delta in writer order that raises");
      last = named;
      frontier.raise(named, raised);
    }
    const ids = new Writers();
    for (const [held] of frontier.entries) ids.held(held);
    const ops: Op[] = [];
    const length = reader.count();
    for (let at = 0; at < length; at++) ops.push(Ops.read(reader, ids));
    reader.finish();
    return new Row(writer, counter, stamp, frontier, ops);
  }

  static decode(bytes: Uint8Array): Row {
    const reader = new Reader(bytes);
    const ids = new Writers();
    const writer = new Writer(reader.take(WRITER).slice());
    const counter = Codec.number(reader, "a u64 within a safe integer");
    const stamp = Codec.number(reader, "a u64 within a safe integer");
    const count = reader.count();
    const known: [Writer, number][] = [];
    for (let at = 0; at < count; at++) {
      const held = ids.readWriter(reader);
      const highest = Codec.number(reader, "a u64 within a safe integer");
      const last = known.at(-1);
      if ((last !== undefined && last[0].hex >= held.hex) || highest === 0)
        reader.refuse("a frontier in writer order");
      known.push([held, highest]);
    }
    const ops: Op[] = [];
    const length = reader.count();
    for (let at = 0; at < length; at++) ops.push(Ops.read(reader, ids));
    reader.finish();
    return new Row(writer, counter, stamp, new Frontier(known), ops);
  }
}
