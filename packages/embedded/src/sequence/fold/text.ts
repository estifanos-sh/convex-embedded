import type { Value } from "convex/values";

import { EmbeddedInvariantError } from "../../lib/error";

import type { Reader } from "../../lib/reader";
import type { Writer as Bytes } from "../../lib/writer";
import type { Rendered } from "../diff";
import type { Id } from "../id";
import { refuse } from "../fits";
import { Codec, type Writers } from "../v2/codec";
import { Values } from "../values";
import { type Covered, type Entry, Register } from "./keyed";
import { Positions, ROOT } from "./positions";
import type { Form, Frontier, Side } from "./row";
import { type Dot, FLOOR, NONE, type Rows, type Scope, type Seen } from "./rows";
import { Shifts } from "./shifts";
import type { Work } from "./work";
import type { Marks, Origins } from "../../../../../docs/spec/fields/conflicts.yaml";
import type {
  Dependents,
  Filter,
  Pending,
  Purged,
  Replaced,
  Rigid,
  Seed,
} from "../../../../../docs/spec/fields/merge.yaml";

export type Lifted = (readonly [number, string, Entry[]])[];

export type Cover = readonly [number, number];

/** {@link Replaced} */
interface Range {
  readonly nodes: Set<number>;
  readonly covered: number[];
}

export type Holds = (row: number, index: number) => readonly [Frontier, Form] | undefined;

const stands = (frontier: Frontier, [by, index]: Cover, [row, at]: Cover, rows: Rows): boolean =>
  by === row ? index > at : rows.names(frontier, rows.meta(by), rows.meta(row));

const compareCover = (a: Cover, b: Cover): number => (a[0] !== b[0] ? a[0] - b[0] : a[1] - b[1]);

const seat = (covers: readonly Cover[], dot: Cover): readonly [number, boolean] => {
  let [low, high] = [0, covers.length];
  while (low < high) {
    const middle = (low + high) >>> 1;
    const held = covers[middle];
    if (held !== undefined && compareCover(held, dot) < 0) low = middle + 1;
    else high = middle;
  }
  const held = covers[low];
  return [low, held !== undefined && compareCover(held, dot) === 0];
};

const [SAME, RISE, FALL] = [0, 1, 2] as const;

/** {@link Seed} */
interface Sowing {
  readonly writer: number;
  readonly first: number;
  len: number;
  step: number | undefined;
}

const takes = (run: Sowing, writer: number, counter: number, gap: number): boolean => {
  const offset = run.len + gap;
  const at = (step: number): number =>
    step === SAME ? run.first : step === RISE ? run.first + offset : run.first - offset;
  const step =
    run.step === undefined
      ? [SAME, RISE, FALL].find((held) => at(held) === counter)
      : at(run.step) === counter
        ? run.step
        : undefined;
  if (step === undefined || writer !== run.writer) return false;
  run.len = offset + 1;
  run.step = step;
  return true;
};

/** {@link Seed} */
interface Marked {
  readonly entries: Entry[];
  readonly found: Map<string, number>;
  readonly stretches: [number, number, number][];
}

const mark = (marked: Marked, entry: Entry, ordinal: number): void => {
  const dot = `${entry.row}:${entry.index}`;
  let held = marked.found.get(dot);
  if (held === undefined) {
    held = marked.entries.length;
    marked.found.set(dot, held);
    marked.entries.push(entry);
  }
  const last = marked.stretches.at(-1);
  if (last !== undefined && last[0] + last[1] === ordinal && last[2] === held) last[1] += 1;
  else marked.stretches.push([ordinal, 1, held]);
};

const spell = (marked: Marked, rows: Rows, out: Bytes, ids: Writers): void => {
  const { entries } = marked;
  const entry = (at: number): Entry => entries[at] ?? missing();
  const order = entries
    .map((_, at) => at)
    .sort((a, b) => rows.order(entry(a).row, entry(a).index, entry(b).row, entry(b).index));
  const rank: number[] = [];
  for (const [at, held] of order.entries()) rank[held] = at;
  out.count(order.length);
  let stamp = 0;
  for (const held of order) {
    const { row, index, value } = entry(held);
    const [at, , counter] = rows.key(row, index);
    if (at > Number.MAX_SAFE_INTEGER || counter > Number.MAX_SAFE_INTEGER)
      refuse("a seed's mark past a safe integer");
    out.count(at - stamp);
    stamp = at;
    ids.writer(out, rows.writer(row));
    out.count(counter);
    out.u32(index);
    out.bool(value !== undefined);
    if (value !== undefined) out.value(value);
  }
  out.count(marked.stretches.length);
  let end = 0;
  for (const [start, len, held] of marked.stretches) {
    out.count(start - end);
    out.count(len);
    out.u32(rank[held] ?? missing());
    end = start + len;
  }
};

const PACKED = Math.floor(Number.MAX_SAFE_INTEGER / 4);

const bounded = (value: bigint, most: number, message: string): number =>
  value <= BigInt(most) ? Number(value) : refuse(message);

const missing = (): never => {
  throw new EmbeddedInvariantError("sequence: a seed's mark it does not hold");
};

/** {@link Marks} */
export class Text {
  pos = new Positions();
  readonly #scalars: string[] = ["\0"];
  readonly #deleters = new Map<number, number[]>();
  readonly #marks = new Map<number, Map<string, Register>>();
  readonly #touched = new Map<number, [number, number][]>();
  readonly #covers = new Map<number, Cover[]>();
  readonly #ranges = new Map<string, Range>();
  readonly #shifts: Shifts[] = [];

  /** {@link Seed} */
  encode(rows: Rows, out: Bytes, ids: Writers): void {
    this.pos.encode(out, ids);
    const live: string[] = [];
    const sown: Sowing[] = [];
    const marks = new Map<string, Marked>();
    let gap = 0;
    for (const run of this.pos.stretches) {
      if (!run.shown) {
        gap += run.len;
        continue;
      }
      for (let node = run.first; node < run.first + run.len; node++) {
        const ordinal = live.length;
        live.push(this.#scalars[node] ?? "\0");
        const { writer, counter } = this.#minted(rows, node);
        const last = sown.at(-1);
        if (last === undefined || !takes(last, writer, counter, gap))
          sown.push({ writer, first: counter, len: 1, step: undefined });
        gap = 0;
        for (const [key, register] of this.#marks.get(node) ?? []) {
          const entry = register.top;
          if (entry === undefined) continue;
          let marked = marks.get(key);
          if (marked === undefined) {
            marked = { entries: [], found: new Map(), stretches: [] };
            marks.set(key, marked);
          }
          mark(marked, entry, ordinal);
        }
      }
    }
    out.str(live.join(""));
    out.count(sown.length);
    for (const run of sown) {
      if (run.first > PACKED) refuse("a seed's counter past its packing");
      ids.writer(out, rows.named(run.writer));
      out.count(run.first * 4 + (run.step ?? SAME));
      out.count(run.len);
    }
    out.count(marks.size);
    for (const [key, marked] of [...marks].sort(([a], [b]) => Values.compare(a, b))) {
      out.str(key);
      spell(marked, rows, out, ids);
    }
  }

  static decode(rows: Rows, reader: Reader, ids: Writers): Text {
    const out = new Text();
    out.pos = Positions.decode(reader, ids);
    const scalars = reader.str()[Symbol.iterator]();
    for (const run of out.pos.stretches)
      for (let node = run.first; node < run.first + run.len; node++) {
        if (run.shown) out.#scalars[node] = String(scalars.next().value ?? "\0");
        else {
          out.#scalars[node] = "\0";
          out.#deleters.set(node, [FLOOR]);
        }
      }
    out.#sow(rows, reader, ids);
    let index: number[] | undefined;
    for (let keys = reader.count(); keys > 0; keys--) {
      const live = (index ??= out.#live());
      const key = reader.str();
      const entries: (readonly [number, number, Value | undefined])[] = [];
      let last: readonly [number, string, number, number] | undefined;
      for (let count = reader.count(); count > 0; count--) {
        const stamp = bounded(
          BigInt(last?.[0] ?? 0) + reader.u64(),
          Number.MAX_SAFE_INTEGER,
          "a seed's mark past a safe integer",
        );
        const writer = ids.readWriter(reader);
        const counter = bounded(
          reader.u64(),
          Number.MAX_SAFE_INTEGER,
          "a seed's mark past a safe integer",
        );
        const index = reader.u32();
        const value = reader.bool() ? reader.value() : undefined;
        const row =
          last !== undefined && last[0] === stamp && last[1] === writer.hex && last[2] === counter
            ? last[3]
            : rows.seed(writer, counter, stamp);
        last = [stamp, writer.hex, counter, row];
        entries.push([row, index, value]);
      }
      let end = 0;
      for (let stretches = reader.count(); stretches > 0; stretches--) {
        const start = end + Codec.number(reader, "a mark over live text");
        const stop = start + Codec.number(reader, "a mark over live text");
        const [row, index, value] = entries[reader.u32()] ?? reader.refuse("a mark over live text");
        for (let ordinal = start; ordinal < stop; ordinal++) {
          const node = live[ordinal] ?? reader.refuse("a mark over live text");
          let held = out.#marks.get(node);
          if (held === undefined) {
            held = new Map();
            out.#marks.set(node, held);
          }
          held.set(key, Register.at(row, index, value));
        }
        end = stop;
      }
    }
    return out;
  }

  /** {@link Seed} */
  #sow(rows: Rows, reader: Reader, ids: Writers): void {
    let runs = reader.count();
    let run: readonly [number, number, number, number, number] | undefined;
    this.pos.sow((node) => {
      if (run === undefined || node >= run[1]) {
        if (runs === 0) reader.refuse("a counter per live scalar");
        runs--;
        const writer = ids.readWriter(reader);
        const [packed, wide] = [reader.u64(), reader.u64()];
        const step = Number(packed & 3n);
        if (wide === 0n || step > FALL) reader.refuse("a counter per live scalar");
        const first = bounded(packed >> 2n, PACKED, "a seed's counter past its packing");
        const len = bounded(
          wide,
          Number.MAX_SAFE_INTEGER - first,
          "a seed's counter past its packing",
        );
        const row =
          step === SAME
            ? rows.seed(writer, first, 0)
            : rows.sow(writer, first, [node, step === RISE]);
        run = [node, node + len, first, step, row];
      }
      const [start, , first, step, row] = run;
      if (step === FALL && first < node - start) reader.refuse("a counter per live scalar");
      return row;
    });
    if (runs > 0) reader.refuse("a counter per live scalar");
  }

  #live(): number[] {
    const live: number[] = [];
    for (const run of this.pos.stretches)
      if (run.shown) for (let node = run.first; node < run.first + run.len; node++) live.push(node);
    return live;
  }

  #minted(rows: Rows, node: number): Dot {
    return rows.minted(this.pos.node(node).row, node);
  }

  reached(rows: Rows, seen: Seen, work: Work): boolean {
    return this.pos.reached((node) => seen.knows(this.#minted(rows, node)), work);
  }

  #shifted(lens: number): Shifts {
    while (this.#shifts.length <= lens) this.#shifts.push(new Shifts());
    return this.#shifts[lens] ?? new Shifts();
  }

  #deleted(rows: Rows, seen: Seen, node: number): boolean {
    return (this.#deleters.get(node) ?? []).some((row) => seen.knows(rows.meta(row)));
  }

  #visible(rows: Rows, seen: Seen, node: number): boolean {
    return seen.knows(this.#minted(rows, node)) && !this.#deleted(rows, seen, node);
  }

  holds(id: Id): boolean {
    return this.pos.find(id) !== undefined;
  }

  #touch(row: number, node: number, length: number): void {
    const spans = this.#touched.get(row);
    if (spans === undefined) {
      this.#touched.set(row, [[node, length]]);
      return;
    }
    const last = spans.at(-1);
    if (last !== undefined && last[0] + last[1] === node) last[1] += length;
    else spans.push([node, length]);
  }

  #open(dot: Cover): void {
    this.#close(dot);
    this.#ranges.set(`${dot[0]}:${dot[1]}`, { nodes: new Set(), covered: [] });
  }

  /** {@link Pending} */
  #close(dot: Cover): Range | undefined {
    const key = `${dot[0]}:${dot[1]}`;
    const range = this.#ranges.get(key);
    if (range === undefined) return undefined;
    this.#ranges.delete(key);
    for (const node of range.covered) {
      const covers = this.#covers.get(node);
      if (covers === undefined) continue;
      const [at, found] = seat(covers, dot);
      if (!found) continue;
      covers.splice(at, 1);
      if (covers.length === 0) this.#covers.delete(node);
    }
    return range;
  }

  #enlist(node: number, covers: readonly Cover[]): void {
    for (const [row, index] of covers) {
      const range = this.#ranges.get(`${row}:${index}`);
      if (range === undefined)
        throw new EmbeddedInvariantError("sequence: a cover over a dot with no range");
      range.covered.push(node);
    }
  }

  #own(node: number, [row, index]: Cover): void {
    this.#ranges.get(`${row}:${index}`)?.nodes.add(node);
  }

  #disown(node: number, [row, index]: Cover): void {
    this.#ranges.get(`${row}:${index}`)?.nodes.delete(node);
  }

  #cover(node: number, cover: Cover): void {
    let covers = this.#covers.get(node);
    if (covers === undefined) {
      covers = [];
      this.#covers.set(node, covers);
    }
    const [at, found] = seat(covers, cover);
    if (found) return;
    covers.splice(at, 0, cover);
    this.#enlist(node, [cover]);
  }

  #covering(node: number): Cover[] {
    return [...(this.#covers.get(node) ?? [])];
  }

  #shared(before: number, after: number): Cover[] {
    const [left, right] = [this.#covers.get(before), this.#covers.get(after)];
    return left === undefined || right === undefined
      ? []
      : left.filter((cover) => seat(right, cover)[1]);
  }

  #spread(start: number, length: number, work: Work): void {
    if (this.#covers.size === 0) return;
    const [before, after] = this.pos.neighbours(start, length, work);
    const shared = this.#shared(before, after);
    if (shared.length === 0) return;
    for (let node = start; node < start + length; node++) {
      this.#covers.set(node, [...shared]);
      this.#enlist(node, shared);
    }
  }

  #refreshed(rows: Rows, at: number, seen: Seen, node: number, work: Work): void {
    const flagged = !this.#deleters.has(node);
    const visible = this.#visible(rows, seen, node);
    this.#shifted(at).set(this.pos, [node, 1], visible === flagged ? undefined : visible, work);
  }

  #refresh(node: number, scope: Scope): void {
    for (const [at, lens] of scope.lenses.entries())
      this.#refreshed(scope.rows, at, lens.seen, node, scope.work);
  }

  absorb(rows: Rows, at: number, seen: Seen, row: number, work: Work): void {
    const spans = this.#touched.get(row);
    if (spans === undefined) return;
    for (const [first, length] of spans)
      for (let node = first; node < first + length; node++)
        if (this.pos.live(node)) this.#refreshed(rows, at, seen, node, work);
  }

  forget(row: number): void {
    this.#touched.delete(row);
  }

  blur(): void {
    this.#shifts.length = 0;
  }

  insert(
    [left, right, side]: readonly [Id | undefined, Id | undefined, Side],
    first: Id,
    text: string,
    minter: Cover,
    holds: Holds,
    scope: Scope,
  ): void {
    const scalars = Array.from(text);
    const [row] = minter;
    const start = this.pos.insert(
      [
        (left === undefined ? undefined : this.pos.find(left)) ?? ROOT,
        (right === undefined ? undefined : this.pos.find(right)) ?? NONE,
        side,
      ],
      [first, scalars.length],
      [row, true],
      scope.work,
    );
    for (const [offset, scalar] of scalars.entries()) this.#scalars[start + offset] = scalar;
    this.#touch(row, start, scalars.length);
    this.#spread(start, scalars.length, scope.work);
    for (const [at, lens] of scope.lenses.entries())
      if (!lens.seen.knows(scope.rows.meta(row)))
        this.#shifted(at).set(this.pos, [start, scalars.length], false, scope.work);
    const dots = this.#covering(start);
    if (dots.length > 0)
      for (let node = start; node < start + scalars.length; node++)
        this.#spanned(node, dots, minter, holds, scope);
  }

  /** {@link Dependents} */
  #spanned(
    node: number,
    covers: readonly Cover[],
    minter: Cover,
    holds: Holds,
    scope: Scope,
  ): void {
    for (const [row, index] of covers) {
      const held = holds(row, index);
      if (
        held?.[1].kind === "delete" &&
        this.#deleters.get(node)?.includes(row) !== true &&
        stands(held[0], [row, index], minter, scope.rows)
      )
        this.#strike(node, [row, index], scope);
    }
    for (const [row, index] of covers) this.#remark(node, [row, index], minter, holds, scope.rows);
  }

  unseat(first: Id, length: number, work: Work): boolean {
    for (let offset = length - 1; offset >= 0; offset--) {
      const node = this.pos.find(first.add(offset));
      if (node === undefined || !this.pos.leaf(node)) return false;
      for (const shifts of this.#shifts) shifts.drop(node);
      this.pos.unseat(node, work);
    }
    return true;
  }

  /** {@link Rigid} */
  reseat(
    [left, right, side]: readonly [Id | undefined, Id | undefined, Side],
    [first, length]: readonly [Id, number],
    [minter, carried]: readonly [Cover, readonly Cover[]],
    holds: Holds,
    scope: Scope,
  ): void {
    this.pos.reseat(
      [
        (left === undefined ? undefined : this.pos.find(left)) ?? ROOT,
        (right === undefined ? undefined : this.pos.find(right)) ?? NONE,
        side,
      ],
      first,
      length,
      true,
      scope.work,
    );
    const start = this.pos.find(first);
    if (start === undefined) return;
    const [before, after] = this.pos.neighbours(start, length, scope.work);
    const shared = this.#shared(before, after);
    for (let node = start; node < start + length; node++) {
      const was = this.#covers.get(node) ?? [];
      this.#covers.delete(node);
      const covers = [...shared];
      for (const cover of was)
        if (seat(carried, cover)[1]) {
          const [at, found] = seat(covers, cover);
          if (!found) covers.splice(at, 0, cover);
        } else if (!seat(shared, cover)[1]) this.#left(node, cover, holds, scope.rows);
      this.#enlist(
        node,
        shared.filter((cover) => !seat(was, cover)[1]),
      );
      if (covers.length > 0) this.#covers.set(node, covers);
      this.#spanned(node, shared, minter, holds, scope);
      if (this.#deleters.has(node)) this.pos.show(node, false, scope.work);
      this.#refresh(node, scope);
    }
  }

  #left(node: number, [by, index]: Cover, holds: Holds, rows: Rows): void {
    this.#disown(node, [by, index]);
    const held = holds(by, index)?.[1];
    if (held?.kind === "delete") {
      const deleters = this.#deleters.get(node);
      if (deleters === undefined) return;
      const kept = deleters.filter((row) => row !== by);
      if (kept.length === 0) this.#deleters.delete(node);
      else this.#deleters.set(node, kept);
    } else if (held?.kind === "mark") this.#unmarked(node, held.key, [by, index], rows);
  }

  #unmarked(node: number, key: string, [by, index]: Cover, rows: Rows): void {
    const marks = this.#marks.get(node);
    const register = marks?.get(key);
    if (marks === undefined || register === undefined) return;
    register.drop(rows, by, index);
    if (register.empty) marks.delete(key);
    if (marks.size === 0) this.#marks.delete(node);
  }

  #strike(node: number, [row, index]: Cover, scope: Scope): void {
    this.#own(node, [row, index]);
    const held = this.#deleters.get(node);
    if (held === undefined) {
      this.#deleters.set(node, [row]);
      this.pos.show(node, false, scope.work);
    } else held.push(row);
    this.#touch(row, node, 1);
    this.#refresh(node, scope);
  }

  #remark(node: number, dot: Cover, changer: Cover, holds: Holds, rows: Rows): void {
    const held = holds(dot[0], dot[1]);
    if (held === undefined) return;
    const [frontier, form] = held;
    if (form.kind !== "mark" || !stands(frontier, dot, changer, rows)) return;
    const [by, index] = dot;
    const own = rows.meta(by);
    const visible =
      rows.names(frontier, own, this.#minted(rows, node)) &&
      !(this.#deleters.get(node) ?? []).some(
        (row) => row !== by && rows.names(frontier, own, rows.meta(row)),
      ) &&
      !(this.#covers.get(node) ?? []).some(
        (cover) =>
          cover[0] === by && cover[1] < index && holds(cover[0], cover[1])?.[1].kind === "delete",
      );
    const marked = this.#marks.get(node)?.get(form.key)?.holds(rows, by, index) === true;
    if (visible && !marked) {
      this.#own(node, dot);
      let marks = this.#marks.get(node);
      if (marks === undefined) {
        marks = new Map();
        this.#marks.set(node, marks);
      }
      let register = marks.get(form.key);
      if (register === undefined) {
        register = new Register();
        marks.set(form.key, register);
      }
      register.push(rows, by, index, form.value);
    } else if (!visible && marked) {
      this.#disown(node, dot);
      this.#unmarked(node, form.key, dot, rows);
    }
  }

  #remarks(node: number, changer: Cover, holds: Holds, rows: Rows): void {
    for (const [row, index] of this.#covering(node))
      this.#remark(node, [row, index], changer, holds, rows);
  }

  minter(rows: Rows, id: Id): Dot | undefined {
    const node = this.pos.find(id);
    return node === undefined ? undefined : this.#minted(rows, node);
  }

  bare(first: Id, length: number, row: number): boolean {
    for (let offset = 0; offset < length; offset++) {
      const node = this.pos.find(first.add(offset));
      if (node !== undefined && !this.pos.bare(node, row)) return false;
    }
    return true;
  }

  uninsert(first: Id, length: number, work: Work): boolean {
    for (let offset = length - 1; offset >= 0; offset--) {
      const node = this.pos.find(first.add(offset));
      if (node === undefined) continue;
      if (!this.pos.leaf(node)) return false;
      for (const shifts of this.#shifts) shifts.drop(node);
      this.pos.unlink(node, work);
      this.#deleters.delete(node);
      this.#marks.delete(node);
      for (const cover of this.#covers.get(node) ?? []) this.#disown(node, cover);
      this.#covers.delete(node);
    }
    return true;
  }

  range(first: Id, last: Id, work: Work): number[] {
    const [from, to] = [this.pos.find(first), this.pos.find(last)];
    if (from === undefined || to === undefined) return [];
    const nodes: number[] = [];
    this.pos.range(from, to, work, (node) => nodes.push(node));
    return nodes;
  }

  delete(
    seen: Seen,
    [first, last]: readonly [Id, Id],
    [row, index, pending]: readonly [number, number, boolean],
    holds: Holds,
    scope: Scope,
  ): void {
    this.#open([row, index]);
    for (const node of this.range(first, last, scope.work)) {
      if (pending) this.#cover(node, [row, index]);
      if (!seen.knows(this.#minted(scope.rows, node))) continue;
      this.#strike(node, [row, index], scope);
      this.#remarks(node, [row, index], holds, scope.rows);
    }
  }

  #take(dot: Cover): number[] {
    const range = this.#close(dot);
    return range === undefined ? [] : [...range.nodes].sort((a, b) => a - b);
  }

  undelete([row, index]: readonly [number, number], holds: Holds, scope: Scope): void {
    for (const node of this.#take([row, index])) {
      scope.work.walked += 1;
      const held = this.#deleters.get(node);
      if (held === undefined) continue;
      const at = held.indexOf(row);
      if (at < 0) continue;
      held.splice(at, 1);
      if (held.length === 0) {
        this.#deleters.delete(node);
        this.pos.show(node, true, scope.work);
      }
      this.#refresh(node, scope);
      this.#remarks(node, [row, index], holds, scope.rows);
    }
  }

  mark(
    seen: Seen,
    [first, last]: readonly [Id, Id],
    key: string,
    value: Value | undefined,
    [row, index, pending]: readonly [number, number, boolean],
    scope: Scope,
  ): void {
    const { rows, work } = scope;
    this.#open([row, index]);
    for (const node of this.range(first, last, work)) {
      if (pending) this.#cover(node, [row, index]);
      if (!this.#visible(rows, seen, node)) continue;
      this.#own(node, [row, index]);
      let held = this.#marks.get(node);
      if (held === undefined) {
        held = new Map();
        this.#marks.set(node, held);
      }
      let register = held.get(key);
      if (register === undefined) {
        register = new Register();
        held.set(key, register);
      }
      register.push(rows, row, index, value);
    }
  }

  unmark(rows: Rows, [row, index]: readonly [number, number], work: Work): void {
    for (const node of this.#take([row, index])) {
      work.walked += 1;
      const held = this.#marks.get(node);
      if (held === undefined) continue;
      for (const [key, register] of held) {
        register.drop(rows, row, index);
        if (register.empty) held.delete(key);
      }
      if (held.size === 0) this.#marks.delete(node);
    }
  }

  /** {@link Pending} */
  settled(dot: Cover): void {
    this.#close(dot);
  }

  lift(rows: Rows, row: number, first: Id, last: Id, work: Work): Lifted {
    const lifted: Lifted = [];
    for (const node of this.range(first, last, work))
      for (const [key, register] of this.#marks.get(node) ?? []) {
        const taken = register.take(rows, row);
        if (taken.length > 0) lifted.push([node, key, taken]);
      }
    return lifted;
  }

  land(rows: Rows, lifted: Lifted): void {
    for (const [node, key, entries] of lifted) {
      let held = this.#marks.get(node);
      if (held === undefined) {
        held = new Map();
        this.#marks.set(node, held);
      }
      let register = held.get(key);
      if (register === undefined) {
        register = new Register();
        held.set(key, register);
      }
      register.put(rows, entries);
    }
  }

  /** {@link Filter} */
  at(lens: number | undefined, rank: number, work: Work): number | undefined {
    const shifts = lens === undefined ? undefined : this.#shifts[lens];
    return shifts === undefined ? this.pos.seek(rank, work) : shifts.seek(this.pos, rank, work);
  }

  /** {@link Origins} */
  origin(
    rows: Rows,
    [seen, lens]: readonly [Seen, number | undefined],
    rank: number,
    work: Work,
  ): readonly [Id | undefined, Id | undefined, Side] | undefined {
    const at = rank === 0 ? ROOT : this.at(lens, rank - 1, work);
    if (at === undefined) return undefined;
    const [left, right, side] = this.pos.origin(
      at,
      (node) => seen.knows(this.#minted(rows, node)),
      work,
    );
    const id = (node: number): Id | undefined =>
      node === ROOT || node === NONE ? undefined : this.pos.node(node).id;
    return [id(left), id(right), side];
  }

  id(node: number): Id {
    return this.pos.node(node).id;
  }

  rendered(rows: Rows, seen: Seen, rich: boolean, work: Work): readonly [string, Rendered[]] {
    let text = "";
    const stretches: Rendered[] = [];
    const open = new Map<string, readonly [number, Value]>();
    let rank = 0;
    const whole = seen.whole;
    this.pos.each(work, (at, shown) => {
      if (!(whole ? shown : this.#visible(rows, seen, at))) return true;
      text += this.#scalars[at] ?? "";
      const marked = rich ? this.#marks.get(at) : undefined;
      if (marked !== undefined || open.size > 0) {
        const winners = new Map<string, Value>();
        for (const [key, register] of marked ?? []) {
          const value = register.value(rows, seen, work);
          if (value !== undefined) winners.set(key, value);
        }
        for (const [key, [from, held]] of open) {
          const value = winners.get(key);
          if (value === undefined || !Values.equal(value, held)) {
            open.delete(key);
            stretches.push([from, rank, key, held]);
          }
        }
        for (const [key, value] of winners) if (!open.has(key)) open.set(key, [rank, value]);
      }
      rank += 1;
      return true;
    });
    for (const [key, [from, held]] of open) stretches.push([from, rank, key, held]);
    stretches.sort((a, b) => (a[0] !== b[0] ? a[0] - b[0] : Values.compare(a[2], b[2])));
    return [text, stretches];
  }

  value(rows: Rows, seen: Seen, rich: boolean, work: Work): Value {
    const [text, stretches] = this.rendered(rows, seen, rich, work);
    if (!rich) return text;
    return {
      marks: stretches.map(([from, to, key, value]) => ({ from, key, to, value })),
      text,
    };
  }

  /** {@link Purged} */
  purge(covered: Covered): void {
    for (const row of this.#touched.keys()) if (covered(row)) this.#touched.delete(row);
    for (const [node, deleters] of this.#deleters) {
      const kept = deleters.find(covered);
      if (kept !== undefined)
        this.#deleters.set(
          node,
          deleters.filter((row) => row === kept || !covered(row)),
        );
    }
    for (const marks of this.#marks.values())
      for (const register of marks.values()) register.purge(covered);
  }

  shape(rows: Rows, out: Bytes): void {
    const compare = (
      a: readonly [string, number, ...unknown[]],
      b: readonly [string, number, ...unknown[]],
    ): number => (a[0] !== b[0] ? (a[0] < b[0] ? -1 : 1) : a[1] - b[1]);
    for (const at of this.pos.ordered) {
      const node = this.pos.node(at);
      out.raw(node.id.bytes);
      out.raw(this.pos.node(node.parent).id.bytes);
      out.bool(node.side === "left");
      const minted = this.#minted(rows, at);
      out.raw(rows.named(minted.writer).bytes);
      out.count(minted.counter);
      const deleters = (this.#deleters.get(at) ?? [])
        .map((row) => {
          const [writer, counter] = rows.dot(row);
          return [writer.hex, counter, writer] as const;
        })
        .sort(compare);
      out.count(deleters.length);
      for (const [, counter, writer] of deleters) {
        out.raw(writer.bytes);
        out.count(counter);
      }
      const marks = [...(this.#marks.get(at) ?? [])]
        .flatMap(([key, register]) =>
          register.entries.map((entry) => {
            const [writer, counter] = rows.dot(entry.row);
            return { dot: [writer.hex, counter] as const, writer, key, entry };
          }),
        )
        .sort((a, b) => compare(a.dot, b.dot) || a.entry.index - b.entry.index);
      out.count(marks.length);
      for (const { dot: held, writer, key, entry } of marks) {
        out.raw(writer.bytes);
        out.count(held[1]);
        out.u32(entry.index);
        out.str(key);
        if (entry.value === undefined) out.byte(0);
        else {
          out.byte(1);
          out.value(entry.value);
        }
      }
    }
  }
}
