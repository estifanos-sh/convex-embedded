import { Id } from "../../sequence/id";
import { hostedError } from "../../lib/error";
import { type Op, Row } from "../../sequence/fold/row";
import type { MutationCtx } from "../server";
import { Absorbed, type Seated } from "./absorbed";
import type { Cut } from "./cut";
import { Fragment, type Known, type Run, Scalars } from "./fragment";
import type { Ids } from "./ids";
import { Keys } from "./keys";
import { Log, type Past } from "./log";
import { Stepper } from "./stepper";
import type { Container, Entry, Hit, Tree } from "./tree";
import { View } from "./view";
import type {
  Absorbed as AbsorbedLaw,
  Asked,
  Dead,
  Forced,
  Highest,
  Intervals,
  Moved,
  Paged,
  Unplaced,
} from "../../../../../docs/spec/fields/log.yaml";
import type { Edges, Rendered, Written } from "../../../../../docs/spec/fields/log.yaml";

const broken = (what: string) => hostedError("EMBEDDED_INVARIANT", what);

const EMPTY_PAGE = '{"w":[],"r":[]}';
const RUNS = 128;
/** {@link Paged} */
export const PAGE_SCALARS = 16_384;

export interface Unit {
  readonly op: Op;
  readonly row: Row;
  readonly index: number;
  readonly at: Past;
}

interface Source {
  readonly first: Id;
  readonly len: number;
  readonly left: Id | undefined;
  readonly right: Id | undefined;
  readonly at: Past;
}

type Item =
  | { readonly unit: Unit; readonly mask?: Known; readonly seated?: undefined }
  | { readonly seated: Seated; readonly unit?: undefined };

export type Interval = readonly [string, string];

export interface Group {
  readonly hits: Hit[];
  readonly fragment: Fragment;
  readonly lo: string;
  readonly hi: string | undefined;
  readonly offset: number;
  readonly shown: number;
  readonly unit: number;
  readonly units: number;
}

const merged = (intervals: readonly Interval[]): Interval[] => {
  const sorted = [...intervals].sort((a, b) => (a[0] < b[0] ? -1 : a[0] > b[0] ? 1 : 0));
  const out: [string, string][] = [];
  for (const [lo, hi] of sorted) {
    const last = out.at(-1);
    if (last !== undefined && lo <= last[1]) last[1] = hi > last[1] ? hi : last[1];
    else out.push([lo, hi]);
  }
  return out;
};

const within = (interval: Interval, group: Group): boolean =>
  interval[0] < (group.hi ?? `${Keys.MAX}~`) && group.lo <= interval[1];

const width = ({ form }: Op): number => (form.kind === "insert" ? Scalars.count(form.text) : 0);

const minting = (item: Item): readonly [Id, number] | undefined => {
  if (item.seated !== undefined) return [item.seated.run.first, item.seated.run.len];
  const { form } = item.unit.op;
  return form.kind === "insert" ? [form.first, width(item.unit.op)] : undefined;
};

/** {@link Intervals} */
export class Placer {
  /** {@link Unplaced}: each writer's least counter whose row this placing could not place. */
  readonly skipped = new Map<string, number>();
  #ids: Ids | undefined;
  readonly #stepping: (Stepper | undefined)[] = [];

  private constructor(
    private readonly tree: Tree,
    private readonly items: readonly Item[],
    private readonly intervals: readonly (Interval | undefined)[],
    private readonly groups: readonly Group[],
  ) {}

  /** {@link Forced}, {@link Moved}, {@link Highest} */
  static async open(
    this: void,
    ids: Ids,
    tree: Tree,
    units: readonly Unit[],
    since?: bigint,
    absorbed?: Absorbed,
  ): Promise<Placer> {
    const items = Placer.#items(units, absorbed);
    const minted = new Map<string, (readonly [number, number, number])[]>();
    for (const [at, item] of items.entries()) {
      const held = minting(item);
      if (held === undefined) continue;
      const [first, len] = held;
      const spans = minted.get(first.writer.hex) ?? [];
      spans.push([first.clock, first.clock + len - 1, at]);
      minted.set(first.writer.hex, spans);
    }
    for (const spans of minted.values()) spans.sort((a, b) => a[0] - b[0]);
    const minter = (id: Id): number | undefined => {
      const spans = minted.get(id.writer.hex);
      if (spans === undefined) return undefined;
      let low = 0;
      let high = spans.length;
      while (low < high) {
        const mid = (low + high) >>> 1;
        if ((spans[mid]?.[0] ?? 0) <= id.clock) low = mid + 1;
        else high = mid;
      }
      const span = spans[low - 1];
      return span !== undefined && id.clock <= span[1] ? span[2] : undefined;
    };
    const known = new Map<string, string | undefined>();
    const stated = items
      .flatMap((item) => Placer.#ends(item))
      .filter((id): id is Id => id !== undefined && minter(id) === undefined);
    const lying = new Map<string, [number, number, string][]>();
    const lies = (id: Id): string | undefined => {
      const spans = lying.get(id.writer.hex);
      if (spans === undefined) return undefined;
      let [low, high] = [0, spans.length];
      while (low < high) {
        const mid = (low + high) >>> 1;
        if ((spans[mid]?.[0] ?? 0) <= id.clock) low = mid + 1;
        else high = mid;
      }
      const span = spans[low - 1];
      return span !== undefined && id.clock <= span[1] ? span[2] : undefined;
    };
    const read = new Set<string>();
    for (const id of stated) {
      if (known.has(id.key)) continue;
      const held = lies(id);
      if (held !== undefined) {
        known.set(id.key, ids.hold(id, held));
        continue;
      }
      const k = await ids.key(id);
      known.set(id.key, k);
      if (k === undefined || read.has(k)) continue;
      const hit = await tree.page(k, false);
      if (hit === undefined || hit.k !== k) continue;
      read.add(k);
      await tree.load([hit]);
      for (const { first, len } of Fragment.load([hit.body ?? EMPTY_PAGE]).runs) {
        const spans = lying.get(first.writer.hex) ?? [];
        let [low, high] = [0, spans.length];
        while (low < high) {
          const mid = (low + high) >>> 1;
          if ((spans[mid]?.[0] ?? 0) <= first.clock) low = mid + 1;
          else high = mid;
        }
        spans.splice(low, 0, [first.clock, first.clock + len - 1, k]);
        lying.set(first.writer.hex, spans);
      }
    }
    const done: (Interval | undefined | null)[] = items.map(() => null);
    const interval = (at: number, seen: Set<number>): Interval | undefined => {
      const held = done[at];
      if (held !== null && held !== undefined) return held;
      if (held === undefined || seen.has(at)) return undefined;
      seen.add(at);
      const item = items[at];
      if (item === undefined) return undefined;
      const [first, second] = Placer.#ends(item);
      const end = (id: Id | undefined, which: 0 | 1): string | undefined => {
        if (id === undefined) return which === 0 ? Keys.MIN : Keys.MAX;
        const by = minter(id);
        if (by === undefined) return known.get(id.key);
        return by === at ? Keys.MAX : interval(by, seen)?.[which];
      };
      const [lo, hi] = [end(first, 0), end(second, 1)];
      const out: Interval | undefined =
        lo === undefined || hi === undefined ? undefined : lo <= hi ? [lo, hi] : [hi, lo];
      done[at] = out;
      return out;
    };
    const intervals = items.map((_, at) => interval(at, new Set()));
    const runs = merged(intervals.filter((held) => held !== undefined));
    const solid = items.flatMap((item, at): Interval[] => {
      const held = intervals[at];
      if (held === undefined) return [];
      return minting(item) !== undefined
        ? [held]
        : [
            [held[0], held[0]],
            [held[1], held[1]],
          ];
    });
    const hits =
      runs.length === 0 && since === undefined ? [] : await tree.descend(runs, solid, since);
    await tree.load(hits);
    const groups: Hit[][] = [];
    for (const hit of hits) {
      const group = groups.at(-1);
      if (group !== undefined && group.at(-1)?.hi === hit.lo) group.push(hit);
      else groups.push([hit]);
    }
    const placing = new Placer(
      tree,
      items,
      intervals,
      groups.map((held) => ({
        hits: held,
        fragment: Fragment.load(held.map(({ body }) => body ?? '{"w":[],"r":[]}')),
        lo: held[0]?.lo ?? Keys.MIN,
        hi: held.at(-1)?.hi,
        offset: held[0]?.offset ?? 0,
        shown: held.reduce((sum, { vis }) => sum + vis, 0),
        unit: held[0]?.units ?? 0,
        units: held.reduce((sum, { u }) => sum + u, 0),
      })),
    );
    placing.#ids = ids;
    placing.#place();
    return placing;
  }

  /** {@link Written} */
  static async whole(
    this: void,
    ids: Ids,
    tree: Tree,
    units: readonly Unit[],
    absorbed?: Absorbed,
  ): Promise<Placer> {
    const items = Placer.#items(units, absorbed);
    const named = items
      .flatMap((item) => Placer.#ends(item))
      .filter((id): id is Id => id !== undefined);
    const keys = await Promise.all(named.map((id) => ids.key(id)));
    const solid = keys.flatMap((key): Interval[] => (key === undefined ? [] : [[key, key]]));
    const hits = await tree.descend([[Keys.MIN, Keys.MAX]], solid);
    await tree.load(hits);
    const fragment = Fragment.load(hits.map(({ body }) => body ?? '{"w":[],"r":[]}'));
    const group: Group = {
      hits,
      fragment,
      lo: Keys.MIN,
      hi: undefined,
      offset: 0,
      shown: hits.reduce((sum, { vis }) => sum + vis, 0),
      unit: 0,
      units: hits.reduce((sum, { u }) => sum + u, 0),
    };
    const placing = new Placer(
      tree,
      items,
      items.map(() => [Keys.MIN, Keys.MAX] as const),
      [group],
    );
    placing.#place();
    return placing;
  }

  /** {@link AbsorbedLaw}, {@link Asked}: what this placing's rows in `after` and `through` placed. */
  absorbed(
    slot: string,
    [after, through]: readonly [View, View],
    state: View,
    shown: View,
    own: string | undefined,
  ): Absorbed {
    const { holds } = new Absorbed(slot, after, through, [], [], state);
    const low: Known = (writer, counter) =>
      counter <= Math.max(after.get(writer), state.get(writer));
    const high: Known = (writer, counter) => counter <= through.get(writer);
    const sources = new Map<string, Source[]>();
    const source = (held: Source): void => {
      const { hex } = held.first.writer;
      const listed = sources.get(hex);
      if (listed === undefined) sources.set(hex, [held]);
      else listed.push(held);
    };
    for (const item of this.items)
      if (item.seated !== undefined) {
        const { run, left, right, at } = item.seated;
        source({ first: run.first, len: run.len, left, right, at });
      } else if (holds(item.unit.row.writer.hex, item.unit.row.counter)) {
        const { form } = item.unit.op;
        if (form.kind === "insert")
          source({
            first: form.first,
            len: width(item.unit.op),
            left: form.left,
            right: form.right,
            at: item.unit.at,
          });
      }
    for (const listed of sources.values()) listed.sort((a, b) => a.first.clock - b.first.clock);
    const runs: Seated[] = [];
    const ranged = new Set<string>();
    for (const { fragment } of this.groups)
      for (const whole of fragment.runs)
        for (const run of Fragment.cut(whole, [low, high, shown.knows])) {
          const deleters = run.deleters.filter(({ writer, counter }) => holds(writer, counter));
          const marks = run.marks.filter(({ writer, counter }) => holds(writer, counter));
          if (!holds(run.writer, run.counter)) {
            for (const { writer, counter, rise } of deleters)
              for (let at = 0; at < (rise === 0 ? 1 : run.len); at++)
                ranged.add(`${writer}:${counter + rise * at}`);
            for (const { writer, counter } of marks) ranged.add(`${writer}:${counter}`);
            continue;
          }
          const held = Placer.#source(sources.get(run.first.writer.hex) ?? [], run.first);
          if (held === undefined) throw broken("an absorbed scalar no row or run inserted");
          const [left, right] = run.first.equals(held.first)
            ? [held.left, held.right]
            : run.side === "right"
              ? [run.anchor, held.right]
              : [held.left, run.anchor];
          const dead = run.dead
            ? run.deleters
            : deleters.filter(
                ({ writer, counter }) =>
                  writer === own &&
                  run.writer === own &&
                  shown.knows(writer, counter) === shown.knows(run.writer, run.counter),
              );
          runs.push({
            run:
              dead.length === 0
                ? { ...run, deleters, marks }
                : { ...run, text: "", deleters: dead.slice(0, 1), marks: [], dead: true },
            left,
            right,
            at: held.at,
          });
        }
    const joined = Placer.#joined(runs);
    joined.sort((a, b) => Log.order(a.at, b.at) || a.run.first.clock - b.run.first.clock);
    const units = this.items.flatMap(({ unit }) =>
      unit !== undefined &&
      unit.op.form.kind !== "insert" &&
      holds(unit.row.writer.hex, unit.row.counter) &&
      ranged.has(`${unit.row.writer.hex}:${unit.row.counter}`)
        ? [
            {
              ...unit,
              row: new Row(unit.row.writer, unit.row.counter, unit.row.stamp, unit.row.frontier, [
                unit.op,
              ]),
            },
          ]
        : [],
    );
    return new Absorbed(slot, after, through, joined, units, state);
  }

  /** {@link Asked} */
  static #joined(this: void, runs: readonly Seated[]): Seated[] {
    const out: Seated[] = [];
    const same = (a: Id | undefined, b: Id | undefined): boolean =>
      a === undefined ? b === undefined : b !== undefined && a.equals(b);
    for (const seated of [...runs].sort((a, b) => Id.compare(a.run.first, b.run.first))) {
      const low = out.at(-1);
      const { run } = seated;
      const joined =
        low === undefined || !low.run.first.add(low.run.len).equals(run.first)
          ? undefined
          : run.side === "left"
            ? same(seated.left, low.left) && same(seated.right, run.anchor)
              ? Fragment.joined(run, low.run)
              : undefined
            : same(seated.left, run.anchor) && same(seated.right, low.right)
              ? Fragment.joined(low.run, run)
              : undefined;
      if (low === undefined || joined === undefined) out.push(seated);
      else out[out.length - 1] = { ...low, run: joined };
    }
    return out;
  }

  static #source(this: void, sources: readonly Source[], id: Id): Source | undefined {
    let [low, high] = [0, sources.length];
    while (low < high) {
      const middle = (low + high) >>> 1;
      const held = sources[middle];
      if (held === undefined || held.first.clock + held.len > id.clock) high = middle;
      else low = middle + 1;
    }
    const held = sources[low];
    return held !== undefined && held.first.clock <= id.clock ? held : undefined;
  }

  get fragment(): Fragment | undefined {
    return this.groups[0]?.fragment;
  }

  get placed(): readonly Group[] {
    return this.groups;
  }

  /** {@link AbsorbedLaw} */
  static #items(this: void, units: readonly Unit[], absorbed: Absorbed | undefined): Item[] {
    if (absorbed === undefined) return units.map((unit) => ({ unit }));
    const { holds } = absorbed;
    const held: Item[] = [
      ...absorbed.runs.map((seated) => ({ seated })),
      ...absorbed.units.map((unit) => ({ unit, mask: holds })),
    ].sort((a, b) => Log.order(Placer.#at(a), Placer.#at(b)));
    const out: Item[] = [];
    let next = 0;
    for (const unit of units) {
      if (holds(unit.row.writer.hex, unit.row.counter)) continue;
      for (; next < held.length; next++) {
        const item = held[next];
        if (item === undefined || Log.order(Placer.#at(item), unit.at) > 0) break;
        out.push(item);
      }
      out.push({ unit });
    }
    out.push(...held.slice(next));
    return out;
  }

  static #at(this: void, item: Item): Past {
    return item.seated === undefined ? item.unit.at : item.seated.at;
  }

  static #ends(this: void, item: Item): readonly (Id | undefined)[] {
    if (item.seated !== undefined) return [item.seated.left, item.seated.right];
    const { form } = item.unit.op;
    switch (form.kind) {
      case "insert":
        return [form.left, form.right];
      case "delete":
      case "mark":
        return [form.first, form.last];
      default:
        return [];
    }
  }

  /** {@link Unplaced}: an insert whose origin a refused row minted is not placed. */
  static #anchored(this: void, fragment: Fragment, item: Item): boolean {
    const held = minting(item);
    if (held === undefined || fragment.holds(held[0])) return true;
    const [left, right] = Placer.#ends(item);
    return (
      (left === undefined || fragment.holds(left)) && (right === undefined || fragment.holds(right))
    );
  }

  #skip({ unit, seated }: Item): void {
    const [writer, counter] =
      seated === undefined
        ? [unit.row.writer.hex, unit.row.counter]
        : [
            seated.run.writer,
            seated.run.counter + Math.min(0, seated.run.rise * (seated.run.len - 1)),
          ];
    this.skipped.set(writer, Math.min(this.skipped.get(writer) ?? counter, counter));
  }

  #place(): void {
    for (const [at, item] of this.items.entries()) {
      const held = this.intervals[at];
      const kind = item.unit?.op.form.kind;
      if (held === undefined) {
        if (item.seated !== undefined || kind === "insert" || kind === "delete") this.#skip(item);
        continue;
      }
      const group = this.groups.find((candidate) => within(held, candidate));
      if (group === undefined) continue;
      if (!Placer.#anchored(group.fragment, item)) {
        this.#skip(item);
        continue;
      }
      if (item.seated === undefined) Placer.put(group.fragment, item.unit, item.mask);
      else if (!group.fragment.holds(item.seated.run.first))
        group.fragment.seat(item.seated.run, item.seated.left, item.seated.right);
    }
  }

  static put(
    this: void,
    fragment: Fragment,
    { op, row, index }: Omit<Unit, "at">,
    mask?: Known,
  ): void {
    const { form } = op;
    const dot = { writer: row.writer.hex, counter: row.counter };
    const authored = View.authored(row).knows;
    const knows: Known =
      mask === undefined
        ? authored
        : (writer, counter) => authored(writer, counter) && !mask(writer, counter);
    switch (form.kind) {
      case "insert":
        if (!fragment.holds(form.first))
          fragment.insert([form.left, form.right, form.side], form.first, form.text, dot);
        return;
      case "delete":
        fragment.delete(form.first, form.last, dot, knows);
        return;
      case "mark":
        fragment.mark(
          form.first,
          form.last,
          {
            key: form.key,
            stamp: row.stamp,
            writer: dot.writer,
            counter: dot.counter,
            index,
            value: form.value,
          },
          knows,
        );
        return;
      default:
    }
  }

  /** {@link Dead} */
  static async bury(
    this: void,
    db: MutationCtx["db"],
    field: string,
    slot: string,
    tree: Tree,
    hits: readonly Hit[],
    keep: Known,
    floor: Known,
    garbage: string[],
    deleted: View,
  ): Promise<void> {
    await tree.load(hits);
    for (const hit of hits) {
      const { runs } = Fragment.load([hit.body ?? EMPTY_PAGE]);
      const { body, n, vis, u, live } = Fragment.encode(runs, keep, floor, deleted);
      if (body === hit.body) continue;
      const id = await db.insert("fieldPages", { field, slot, k: hit.k, body });
      if (hit.id !== undefined) garbage.push(hit.id);
      hit.replace = [{ k: hit.k, id, n, vis, u, live, ts: db.vars.commitTs }];
    }
  }

  /** {@link Rendered}, {@link Edges} */
  cuts(path: readonly string[], rich: boolean, from: View, to: View): Cut[] {
    const out: Cut[] = [];
    const before = from.knows;
    const after = to.knows;
    let [shift, moved] = [0, 0];
    for (const [at, group] of this.groups.entries()) {
      const { fragment } = group;
      const stepping = this.#stepping[at] ?? new Stepper(fragment, from);
      this.#stepping[at] = stepping;
      const { spans, scalars, units } = stepping.step(from, to);
      const [marked, marking] = [stepping.marks(from), stepping.marks(to)];
      const [offset, unit] = [group.offset + shift, group.unit + moved];
      shift += scalars - group.shown;
      moved += units - group.units;
      for (const [from, to, rank, place] of spans) {
        const [was, stretchedBefore, removed] = fragment.render(before, from, to, marked);
        const [now, stretches] = fragment.render(after, from, to, marking);
        if (was === now && JSON.stringify(stretchedBefore) === JSON.stringify(stretches)) continue;
        out.push(
          rich
            ? {
                kind: "text",
                path: [...path],
                rich,
                offset: offset + rank,
                unit: unit + place,
                before: was,
                after: now,
                removed,
                marks: stretches.map(([from, to, key, value]) => ({ from, to, key, value })),
              }
            : Placer.#trimmed(path, offset + rank, unit + place, was, now),
        );
      }
    }
    return out;
  }

  static #trimmed(
    this: void,
    path: readonly string[],
    offset: number,
    unit: number,
    was: string,
    now: string,
  ): Cut {
    let prefix = 0;
    const limit = Math.min(was.length, now.length);
    while (prefix < limit && was.charCodeAt(prefix) === now.charCodeAt(prefix)) prefix++;
    if (prefix > 0 && (was.charCodeAt(prefix - 1) & 0xfc00) === 0xd800) prefix--;
    let suffix = 0;
    while (
      suffix < limit - prefix &&
      was.charCodeAt(was.length - 1 - suffix) === now.charCodeAt(now.length - 1 - suffix)
    )
      suffix++;
    if (suffix > 0 && (was.charCodeAt(was.length - suffix) & 0xfc00) === 0xdc00) suffix--;
    const gone = was.slice(prefix, was.length - suffix);
    return {
      kind: "text",
      path: [...path],
      rich: false,
      offset: offset + Scalars.count(was.slice(0, prefix)),
      unit: unit + prefix,
      before: gone,
      after: now.slice(prefix, now.length - suffix),
      removed: Scalars.count(gone),
    };
  }

  async persist(
    db: MutationCtx["db"],
    field: string,
    slot: string,
    keep: Known,
    floor: Known,
    garbage: string[],
  ): Promise<Container> {
    const ids = this.#ids;
    if (ids === undefined) throw broken("a whole placing persisted");
    for (const group of this.groups) {
      const pages = group.hits.map(() => [] as Run[]);
      let page = 0;
      for (const run of group.fragment.runs) {
        if (run.page >= 0) page = run.page;
        const kept = Fragment.kept(run, keep);
        if (kept !== undefined) pages[page]?.push(kept);
      }
      for (const [at, hit] of group.hits.entries()) {
        if (hit.stub === true) continue;
        const runs = pages[at] ?? [];
        const chunks = Placer.#chunks(runs);
        const keys = [hit.k];
        for (let part = 1; part < chunks.length; part++)
          keys.push(Keys.between(keys[part - 1] ?? hit.k, hit.hi));
        const encoded = chunks.map((chunk) => Fragment.encode(chunk, keep, floor));
        if (encoded.length === 1 && encoded[0]?.body === hit.body) continue;
        const entries: Entry[] = [];
        const moved = new Map<string, (readonly [number, number, string])[]>();
        for (const [part, { body, n, vis, u, live }] of encoded.entries()) {
          const k = keys[part] ?? hit.k;
          const id = await db.insert("fieldPages", { field, slot, k, body });
          entries.push({ k, id, n, vis, u, live, ts: db.vars.commitTs });
          const filing: (readonly [string, readonly [number, number]])[] = [];
          for (const run of chunks[part] ?? []) {
            const span = [run.first.clock, run.first.clock + run.len - 1] as const;
            const hex = run.first.writer.hex;
            if (run.placed) filing.push([hex, span]);
            else if (part > 0) {
              const spans = moved.get(hex) ?? [];
              spans.push([...span, k]);
              moved.set(hex, spans);
            }
          }
          filing.sort(([a, [lo]], [b, [at]]) => (a === b ? lo - at : a < b ? -1 : 1));
          for (const [hex, span] of filing) await ids.add(db, hex, span, k);
        }
        for (const spans of moved.values()) spans.sort(([a], [b]) => a - b);
        await ids.move(db, hit.k, moved);
        if (hit.id !== undefined) garbage.push(hit.id);
        hit.replace = entries;
      }
    }
    return await this.tree.rewrite(db, garbage, slot);
  }

  static #chunks(this: void, runs: readonly Run[]): Run[][] {
    let scalars = 0;
    for (const run of runs) if (!run.dead) scalars += run.len;
    if (runs.length <= 2 * RUNS && scalars <= 2 * PAGE_SCALARS) return [[...runs]];
    const chunks: Run[][] = [];
    let chunk: Run[] = [];
    let held = 0;
    const close = (): void => {
      chunks.push(chunk);
      chunk = [];
      held = 0;
    };
    for (const whole of runs) {
      let run = whole;
      while (!run.dead && held + run.len > PAGE_SCALARS && run.len > 1) {
        const take = PAGE_SCALARS - held;
        if (take <= 0) {
          close();
          continue;
        }
        chunk.push(Fragment.part(run, 0, take));
        run = Fragment.part(run, take, run.len);
        close();
      }
      chunk.push(run);
      if (!run.dead) held += run.len;
      if (chunk.length >= RUNS || held >= PAGE_SCALARS) close();
    }
    if (chunk.length > 0) close();
    return chunks;
  }
}
