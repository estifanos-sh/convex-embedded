import type { Value } from "convex/values";

import { EmbeddedInvariantError } from "../../lib/error";

import type { Reader } from "../../lib/reader";
import type { Writer as Bytes } from "../../lib/writer";
import type { Rendered } from "../diff";
import type { Id } from "../id";
import { refuse } from "../fits";
import { Codec, type Writers } from "../codec";
import { Values } from "../values";
import { type Cover, Covers, seat } from "./covers";
import type { Covered } from "./keyed";
import { type Mark, Over } from "./over";
import { Positions, ROOT, type Run } from "./positions";
import type { Form, Frontier, Side } from "./row";
import { type Dot, FLOOR, NONE, type Rows, type Scope, type Seen } from "./rows";
import { Runs } from "./runs";
import { Sorted } from "../sorted";
import { Shifts } from "./shifts";
import { Touched } from "./touched";
import type { Work } from "./work";
import type { Marks, Origins } from "../../../../../docs/spec/fields/conflicts.yaml";
import type {
  Dependents,
  Filter,
  Unsettled,
  Purged,
  Replaced,
  Rigid,
  Seed,
} from "../../../../../docs/spec/fields/merge.yaml";

/** {@link Replaced} */
interface Range {
  readonly nodes: Set<number>;
  readonly covered: Runs;
}

export type Holds = (row: number, index: number) => readonly [Frontier, Form] | undefined;

const stands = (frontier: Frontier, [by, index]: Cover, [row, at]: Cover, rows: Rows): boolean =>
  by === row ? index > at : rows.names(frontier, rows.meta(by), rows.meta(row));

const dotted = ([row, index]: Cover): string => `${row}:${index}`;

/**
 * A mark made since a purge last met it: its row's writer and counter, then its dot, so a purge
 * reads each writer's covered marks as a prefix.
 */
type Fresh = readonly [number, number, number, number];

/** One run a key's kept covered mark holds: its end, its start and the mark's dot. */
type Kept = readonly [number, number, number, number];

const fourfold = (a: Fresh | undefined, b: Fresh | undefined): number =>
  (a?.[0] ?? 0) - (b?.[0] ?? 0) ||
  (a?.[1] ?? 0) - (b?.[1] ?? 0) ||
  (a?.[2] ?? 0) - (b?.[2] ?? 0) ||
  (a?.[3] ?? 0) - (b?.[3] ?? 0);

const ended = (a: Kept | undefined, b: Kept | undefined): number => (a?.[0] ?? 0) - (b?.[0] ?? 0);

const [SAME, RISE, FALL] = [0, 1, 2] as const;

/** {@link Seed} */
interface Sown {
  readonly writer: number;
  readonly first: number;
  len: number;
  step: number | undefined;
}

const takes = (run: Sown, writer: number, counter: number, gap: number): boolean => {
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
  readonly entries: Mark[];
  readonly found: Map<string, number>;
  readonly stretches: [number, number, number][];
}

const stretch = (marked: Marked, mark: Mark, start: number, length: number): void => {
  const dot = dotted(mark.dot);
  let held = marked.found.get(dot);
  if (held === undefined) {
    held = marked.entries.length;
    marked.found.set(dot, held);
    marked.entries.push(mark);
  }
  marked.stretches.push([start, length, held]);
};

const spell = (marked: Marked, rows: Rows, out: Bytes, ids: Writers): void => {
  const { entries } = marked;
  const entry = (at: number): Mark => entries[at] ?? missing();
  const order = entries
    .map((_, at) => at)
    .sort((a, b) => rows.order(entry(a).dot[0], entry(a).dot[1], entry(b).dot[0], entry(b).dot[1]));
  const rank: number[] = [];
  for (const [at, held] of order.entries()) rank[held] = at;
  out.count(order.length);
  let stamp = 0;
  for (const held of order) {
    const {
      dot: [row, index],
      value,
    } = entry(held);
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
  readonly #marks = new Map<string, Mark>();
  readonly #fresh = new Sorted<Fresh>(fourfold);
  #sown: (readonly [number, number, number, number, number])[] = [];
  readonly #trimmed = new Map<string, Sorted<Kept>>();
  readonly #touched = new Touched();
  readonly #covers = new Covers();
  readonly #ranges = new Map<string, Range>();
  readonly #shifts: Shifts[] = [];

  /** {@link Seed} */
  encode(rows: Rows, out: Bytes, ids: Writers): void {
    this.pos.encode(out, ids);
    const live: string[] = [];
    const sown: Sown[] = [];
    const marks = new Map<string, Marked>();
    const open = new Map<string, readonly [number, Mark]>();
    const close = (key: string, [start, held]: readonly [number, Mark], end: number): void => {
      let marked = marks.get(key);
      if (marked === undefined) {
        marked = { entries: [], found: new Map(), stretches: [] };
        marks.set(key, marked);
      }
      stretch(marked, held, start, end - start);
    };
    let gap = 0;
    new Over(rows, this.#marks.values()).walk(this.pos.stretches, (over, node, shown) => {
      if (!shown) {
        gap += 1;
        return true;
      }
      const ordinal = live.length;
      live.push(this.#scalars[node] ?? "\0");
      const { writer, counter } = this.#minted(rows, node);
      const last = sown.at(-1);
      if (last === undefined || !takes(last, writer, counter, gap))
        sown.push({ writer, first: counter, len: 1, step: undefined });
      gap = 0;
      for (const key of over.changed()) {
        const top = over.top(key);
        const held = open.get(key);
        if (held !== undefined && top !== undefined && held[1] === top) continue;
        if (held !== undefined) {
          open.delete(key);
          close(key, held, ordinal);
        }
        if (top !== undefined) open.set(key, [ordinal, top]);
      }
      return true;
    });
    for (const [key, held] of open) close(key, held, live.length);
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
    let index: (readonly [number, number, number])[] | undefined;
    for (let keys = reader.count(); keys > 0; keys--) {
      const lives = (index ??= out.#lives());
      const key = reader.str();
      const entries: Mark[] = [];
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
        const mark: Mark = { dot: [row, index], key, value, nodes: new Runs() };
        if (out.#marks.has(dotted(mark.dot))) reader.refuse("a mark's stamp");
        out.#marks.set(dotted(mark.dot), mark);
        entries.push(mark);
      }
      let end = 0;
      for (let stretches = reader.count(); stretches > 0; stretches--) {
        const start = end + Codec.number(reader, "a mark over live text");
        const stop = start + Codec.number(reader, "a mark over live text");
        const mark = entries[reader.u32()] ?? reader.refuse("a mark over live text");
        if (!Text.#ordinals(lives, start, stop, mark.nodes)) reader.refuse("a mark over live text");
        end = stop;
      }
      for (const mark of entries)
        if (mark.nodes.empty) out.#marks.delete(dotted(mark.dot));
        else out.#freshen(rows, mark.dot);
    }
    return out;
  }

  /** {@link Seed} */
  #sow(rows: Rows, reader: Reader, ids: Writers): void {
    let runs = reader.count();
    let run: readonly [number, number, number, number, number] | undefined;
    const sown: [number, number, number][] = [];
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
      const last = sown.at(-1);
      if (last !== undefined && last[0] === row && last[1] + last[2] === node) last[2] += 1;
      else sown.push([row, node, 1]);
      return row;
    });
    if (runs > 0) reader.refuse("a counter per live scalar");
    this.#sown = sown.map(([row, first, len]) => {
      const low = rows.minted(row, first).counter;
      const { writer, counter } = rows.minted(row, first + len - 1);
      return [writer, Math.max(low, counter), row, first, len] as const;
    });
    this.#sown.sort((a, b) => a[0] - b[0] || a[1] - b[1] || a[2] - b[2] || a[3] - b[3]);
  }

  /** The live nodes as runs of handles, each with its first's ordinal among them. */
  #lives(): (readonly [number, number, number])[] {
    const out: [number, number, number][] = [];
    let ordinal = 0;
    for (const run of this.pos.stretches) {
      if (!run.shown) continue;
      const last = out.at(-1);
      if (last !== undefined && last[1] + last[2] === run.first) last[2] += run.len;
      else out.push([ordinal, run.first, run.len]);
      ordinal += run.len;
    }
    return out;
  }

  /** The live nodes at ordinals `start..stop` added to `nodes`, or false past the last. */
  static #ordinals(
    lives: readonly (readonly [number, number, number])[],
    from: number,
    stop: number,
    nodes: Runs,
  ): boolean {
    let [low, high] = [0, lives.length];
    while (low < high) {
      const middle = (low + high) >>> 1;
      if ((lives[middle]?.[0] ?? 0) <= from) low = middle + 1;
      else high = middle;
    }
    let at = Math.max(low - 1, 0);
    let start = from;
    while (start < stop) {
      const live = lives[at];
      if (live === undefined) return false;
      const [ordinal, first, length] = live;
      const offset = start - ordinal;
      if (offset < 0 || offset >= length) return false;
      const take = Math.min(length - offset, stop - start);
      nodes.add(first + offset, take);
      start += take;
      at += 1;
    }
    return true;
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

  #freshen(rows: Rows, [row, index]: Cover): void {
    const { writer, counter } = rows.meta(row);
    this.#fresh.add([writer, counter, row, index]);
  }

  #touch(row: number, node: number, length: number): void {
    this.#touched.touch(row, node, length);
  }

  #open(dot: Cover): void {
    this.#close(dot);
    this.#ranges.set(dotted(dot), { nodes: new Set(), covered: new Runs() });
  }

  /** {@link Unsettled} */
  #close(dot: Cover): Range | undefined {
    const key = dotted(dot);
    const range = this.#ranges.get(key);
    if (range === undefined) return undefined;
    this.#ranges.delete(key);
    for (const run of range.covered.runs) this.#covers.remove(run, dot);
    return range;
  }

  #enlist([first, length]: readonly [number, number], covers: readonly Cover[]): void {
    for (const dot of covers) {
      const range = this.#ranges.get(dotted(dot));
      if (range === undefined)
        throw new EmbeddedInvariantError("sequence: a cover over a dot with no range");
      range.covered.add(first, length);
    }
  }

  #own(node: number, dot: Cover): void {
    this.#ranges.get(dotted(dot))?.nodes.add(node);
  }

  #disown(node: number, dot: Cover): void {
    this.#ranges.get(dotted(dot))?.nodes.delete(node);
  }

  #cover(spans: readonly Run[], cover: Cover): void {
    for (const { first, len } of spans) {
      this.#covers.add([first, len], cover);
      this.#enlist([first, len], [cover]);
    }
  }

  #covering(node: number): Cover[] {
    return [...this.#covers.get(node)];
  }

  #shared(before: number, after: number): Cover[] {
    const right = this.#covers.get(after);
    return this.#covers.get(before).filter((cover) => seat(right, cover)[1]);
  }

  #spread(start: number, length: number, work: Work): void {
    if (this.#covers.empty) return;
    const [before, after] = this.pos.neighbours(start, length, work);
    const shared = this.#shared(before, after);
    if (shared.length === 0) return;
    this.#enlist([start, length], shared);
    this.#covers.set([start, length], shared);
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
    for (const [first, length] of this.#touched.spans(row) ?? [])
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
      const was = this.#covers.take(node);
      const covers = [...shared];
      for (const cover of was)
        if (seat(carried, cover)[1]) {
          const [at, found] = seat(covers, cover);
          if (!found) covers.splice(at, 0, cover);
        } else if (!seat(shared, cover)[1]) this.#left(node, cover, holds);
      this.#enlist(
        [node, 1],
        shared.filter((cover) => !seat(was, cover)[1]),
      );
      this.#covers.set([node, 1], covers);
      this.#spanned(node, shared, minter, holds, scope);
      if (this.#deleters.has(node)) this.pos.show(node, false, scope.work);
      this.#refresh(node, scope);
    }
  }

  #left(node: number, [by, index]: Cover, holds: Holds): void {
    this.#disown(node, [by, index]);
    const held = holds(by, index)?.[1];
    if (held?.kind === "delete") {
      const deleters = this.#deleters.get(node);
      if (deleters === undefined) return;
      const kept = deleters.filter((row) => row !== by);
      if (kept.length === 0) this.#deleters.delete(node);
      else this.#deleters.set(node, kept);
    } else if (held?.kind === "mark") this.#unmarked(node, [by, index]);
  }

  #unmarked(node: number, dot: Cover): void {
    const key = dotted(dot);
    const mark = this.#marks.get(key);
    if (mark === undefined) return;
    mark.nodes.remove(node);
    if (mark.nodes.empty) this.#marks.delete(key);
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
      !this.#covers
        .get(node)
        .some(
          (cover) =>
            cover[0] === by && cover[1] < index && holds(cover[0], cover[1])?.[1].kind === "delete",
        );
    const key = dotted(dot);
    const marked = this.#marks.get(key)?.nodes.contains(node) === true;
    if (visible && !marked) {
      let mark = this.#marks.get(key);
      if (mark === undefined) {
        mark = { dot: [by, index], key: form.key, value: form.value, nodes: new Runs() };
        this.#marks.set(key, mark);
      }
      mark.nodes.add(node, 1);
      this.#freshen(rows, mark.dot);
    } else if (!visible && marked) this.#unmarked(node, dot);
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
      for (const cover of this.#covers.take(node)) {
        this.#unmarked(node, cover);
        this.#disown(node, cover);
      }
    }
    return true;
  }

  #range(first: Id, last: Id, work: Work): Run[] {
    const [from, to] = [this.pos.find(first), this.pos.find(last)];
    if (from === undefined || to === undefined) return [];
    const spans: Run[] = [];
    this.pos.range(from, to, work, (run) => spans.push(run));
    return spans;
  }

  /**
   * The nodes of `spans` visible at `seen`: a shown node unless a row `seen` does not name minted
   * it, a hidden one read node by node. A seeded run's nodes stay linked and its own, and its
   * counters lie at or below the seed's floor, below any row folded since, so its unseen nodes are
   * found by arithmetic on its counters. {@link Marks}
   */
  #seenBy(rows: Rows, seen: Seen, spans: readonly Run[], work: Work): Runs {
    const hidden = new Runs();
    const through = seen.through;
    const sown = this.#sown;
    const past = (
      from: number,
      to: number,
      before: (entry: (typeof sown)[number]) => boolean,
    ): number => {
      let [low, high] = [from, to];
      while (low < high) {
        const middle = (low + high) >>> 1;
        const entry = sown[middle];
        if (entry !== undefined && before(entry)) low = middle + 1;
        else high = middle;
      }
      return low;
    };
    for (let at = 0; through !== undefined && at < sown.length;) {
      const writer = sown[at]?.[0] ?? 0;
      const end = past(at, sown.length, (entry) => entry[0] <= writer);
      const known = through[writer];
      if (known !== undefined) at = past(at, end, (entry) => entry[1] <= known);
      for (; at < end; at++) {
        const [, , row, first, len] = sown[at] ?? [0, 0, 0, 0, 0];
        work.walked += 1;
        const [from, to] = Text.#unseen(rows, row, first, len, known);
        hidden.add(from, to - from);
      }
    }
    for (const row of rows.unknown(seen))
      for (const [first, length] of this.#touched.runs(row))
        for (let node = first; node < first + length; node++)
          if (this.pos.live(node) && this.pos.node(node).row === row) hidden.add(node, 1);
    const out = new Runs();
    for (const { first, len, shown } of spans) {
      const end = first + len;
      if (!shown) {
        for (let node = first; node < end; node++)
          if (this.#visible(rows, seen, node)) out.add(node, 1);
        continue;
      }
      let at = first;
      for (const [from, held] of hidden.after(first)) {
        if (from >= end) break;
        if (from > at) out.add(at, from - at);
        at = Math.max(at, from + held);
      }
      if (end > at) out.add(at, end - at);
    }
    return out;
  }

  /**
   * The nodes of a seeded run `first..first + len` whose counters pass `known`, its writer's
   * counter in a frontier (`undefined`: unnamed): a run's counters are one, or rise or fall by one
   * a node.
   */
  static #unseen(
    rows: Rows,
    row: number,
    first: number,
    len: number,
    known: number | undefined,
  ): readonly [number, number] {
    const end = first + len;
    if (known === undefined) return [first, end];
    const low = rows.minted(row, first).counter;
    const high = rows.minted(row, end - 1).counter;
    const past = (counter: number): number => Math.min(len, Math.max(0, counter - known));
    if (low === high) return [first, end];
    return low < high ? [end - past(high), end] : [first, first + past(low)];
  }

  delete(
    seen: Seen,
    [first, last]: readonly [Id, Id],
    [row, index, pending]: readonly [number, number, boolean],
    holds: Holds,
    scope: Scope,
  ): void {
    this.#open([row, index]);
    const spans = this.#range(first, last, scope.work);
    if (pending) this.#cover(spans, [row, index]);
    for (const span of spans)
      for (let node = span.first; node < span.first + span.len; node++) {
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
    this.#open([row, index]);
    const spans = this.#range(first, last, scope.work);
    if (pending) this.#cover(spans, [row, index]);
    const nodes = this.#seenBy(scope.rows, seen, spans, scope.work);
    if (nodes.empty) return;
    const held = this.#marks.get(dotted([row, index]));
    if (held === undefined) {
      this.#marks.set(dotted([row, index]), { dot: [row, index], key, value, nodes });
      this.#freshen(scope.rows, [row, index]);
    } else for (const [start, length] of nodes.runs) held.nodes.add(start, length);
  }

  unmark([row, index]: readonly [number, number], work: Work): void {
    if (this.#close([row, index]) === undefined) return;
    const mark = this.#marks.get(dotted([row, index]));
    if (mark === undefined) return;
    this.#marks.delete(dotted([row, index]));
    work.walked += mark.nodes.runs.length;
  }

  /** {@link Unsettled} */
  settled(dot: Cover): void {
    this.#close(dot);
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
    new Over(rows, rich ? this.#marks.values() : []).walk(this.pos.stretches, (over, at, shown) => {
      work.rendered += 1;
      if (!(whole ? shown : this.#visible(rows, seen, at))) return true;
      text += this.#scalars[at] ?? "";
      for (const key of over.changed()) {
        const won = over.best(key, seen, work)?.value;
        const held = open.get(key);
        if (held !== undefined && won !== undefined && Values.equal(won, held[1])) continue;
        if (held !== undefined) {
          open.delete(key);
          stretches.push([held[0], rank, key, held[1]]);
        }
        if (won !== undefined) open.set(key, [rank, won]);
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

  /**
   * Only what a row covered since the last purge wrote can change: the nodes its touched set holds,
   * and the keys of the marks made since. {@link Purged}
   */
  purge(rows: Rows, covered: Covered, work: Work): void {
    for (const [first, length] of this.#touched.take(covered))
      for (let node = first; node < first + length; node++) {
        work.walked += 1;
        const deleters = this.#deleters.get(node);
        const kept = deleters?.find(covered);
        if (deleters !== undefined && kept !== undefined)
          this.#deleters.set(
            node,
            deleters.filter((row) => row === kept || !covered(row)),
          );
      }
    this.#trim(rows, covered, work);
  }

  /**
   * Each covered mark keeps only the nodes where no later covered mark of its key lies over it: a
   * newly covered mark is laid into its key's envelope, meeting only the kept runs it overlaps.
   * Each writer's covered marks are a prefix of its marks in `fresh`, so a purge reads the marks it
   * covers and one more a writer. {@link Purged}
   */
  #trim(rows: Rows, covered: Covered, work: Work): void {
    const taken: Fresh[] = [];
    let next = this.#fresh.first?.[0];
    while (next !== undefined) {
      const writer = next;
      next = undefined;
      for (const entry of this.#fresh.from([writer, 0, 0, 0])) {
        const [slot, counter, row, index] = entry;
        if (slot !== writer) {
          next = slot;
          break;
        }
        work.walked += 1;
        const meta = rows.meta(row);
        const held =
          meta.writer === slot && meta.counter === counter && this.#marks.has(dotted([row, index]));
        if (held && !covered(row)) {
          for (const later of this.#fresh.from([writer + 1, 0, 0, 0])) {
            next = later[0];
            break;
          }
          break;
        }
        taken.push(entry);
      }
    }
    for (const entry of taken) {
      this.#fresh.delete(entry);
      const [slot, counter, row, index] = entry;
      const meta = rows.meta(row);
      if (meta.writer === slot && meta.counter === counter) this.#lay(rows, [row, index], work);
    }
  }

  /**
   * A newly covered mark laid into its key's envelope: over each kept run it overlaps, the later of
   * the two keeps the nodes they share.
   */
  #lay(rows: Rows, dot: Cover, work: Work): void {
    const mark = this.#marks.get(dotted(dot));
    if (mark === undefined) return;
    let envelope = this.#trimmed.get(mark.key);
    if (envelope === undefined) {
      envelope = new Sorted<Kept>(ended);
      this.#trimmed.set(mark.key, envelope);
    }
    const kept = new Runs();
    for (const [first, length] of mark.nodes.runs) {
      const end = first + length;
      const met: Kept[] = [];
      for (const entry of envelope.from([first + 1, 0, 0, 0])) {
        if (entry[1] >= end) break;
        met.push(entry);
      }
      let at = first;
      for (const entry of met) {
        work.walked += 1;
        const [stop, start, row, index] = entry;
        const [from, to] = [Math.max(start, first), Math.min(stop, end)];
        const held = this.#marks.get(dotted([row, index]));
        if (held === undefined) {
          envelope.delete(entry);
          continue;
        }
        if (rows.order(row, index, dot[0], dot[1]) > 0) {
          if (from > at) kept.add(at, from - at);
          at = to;
          continue;
        }
        envelope.delete(entry);
        if (start < from) envelope.add([from, start, row, index]);
        if (to < stop) envelope.add([stop, to, row, index]);
        held.nodes.cut(from, to - from);
        if (held.nodes.empty) this.#marks.delete(dotted([row, index]));
      }
      if (end > at) kept.add(at, end - at);
    }
    if (kept.empty) {
      this.#marks.delete(dotted(dot));
      return;
    }
    for (const [first, length] of kept.runs) envelope.add([first + length, first, dot[0], dot[1]]);
    this.#marks.set(dotted(dot), { ...mark, nodes: kept });
  }

  shape(rows: Rows, out: Bytes): void {
    const compare = (
      a: readonly [string, number, ...unknown[]],
      b: readonly [string, number, ...unknown[]],
    ): number => (a[0] !== b[0] ? (a[0] < b[0] ? -1 : 1) : a[1] - b[1]);
    const over = new Map<number, Mark[]>();
    new Over(rows, this.#marks.values()).walk(this.pos.stretches, (marks, node) => {
      const held = marks.all;
      if (held.length > 0) over.set(node, held);
      return true;
    });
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
      const marks = (over.get(at) ?? [])
        .map((mark) => {
          const [writer, counter] = rows.dot(mark.dot[0]);
          return { dot: [writer.hex, counter] as const, writer, mark };
        })
        .sort((a, b) => compare(a.dot, b.dot) || a.mark.dot[1] - b.mark.dot[1]);
      out.count(marks.length);
      for (const { dot: held, writer, mark } of marks) {
        out.raw(writer.bytes);
        out.count(held[1]);
        out.u32(mark.dot[1]);
        out.str(mark.key);
        if (mark.value === undefined) out.byte(0);
        else {
          out.byte(1);
          out.value(mark.value);
        }
      }
    }
  }
}
