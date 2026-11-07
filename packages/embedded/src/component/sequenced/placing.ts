import type { Id } from "../../sequence/id";
import { type Op, Row } from "../../sequence/fold/row";
import type { MutationCtx } from "../server";
import type { Cut } from "./cut";
import { Bytes } from "./bytes";
import { Fragment, type Known, type Run, Scalars } from "./fragment";
import { Ids } from "./ids";
import { Keys } from "./keys";
import type { Container, Entry, Hit, Tree } from "./tree";
import { View } from "./view";
import type {
  Dead,
  Forced,
  Highest,
  Intervals,
  Unplaced,
} from "../../../../../docs/spec/fields/log.yaml";
import type { Rendered, Written } from "../../../../../docs/spec/fields/log.yaml";

const EMPTY_PAGE = '{"w":[],"r":[]}';
const RUNS = 128;
const TEXT = 16_384;

export interface Unit {
  readonly op: Op;
  readonly row: Row;
  readonly index: number;
}

type Interval = readonly [string, string];

interface Group {
  readonly hits: Hit[];
  readonly fragment: Fragment;
  readonly lo: string;
  readonly hi: string | undefined;
  readonly offset: number;
  readonly shown: number;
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

/** {@link Intervals} */
export class Placing {
  skipped = 0;

  private constructor(
    private readonly tree: Tree,
    private readonly units: readonly Unit[],
    private readonly intervals: readonly (Interval | undefined)[],
    private readonly groups: readonly Group[],
  ) {}

  /** {@link Forced} */
  static async open(
    this: void,
    ids: Ids,
    tree: Tree,
    units: readonly Unit[],
    regions: readonly Op[] = [],
  ): Promise<Placing> {
    const minted = new Map<string, (readonly [number, number, number])[]>();
    for (const [at, { op }] of units.entries())
      if (op.form.kind === "insert") {
        const held = minted.get(op.form.first.writer.hex) ?? [];
        held.push([op.form.first.clock, op.form.first.clock + width(op) - 1, at]);
        minted.set(op.form.first.writer.hex, held);
      }
    const minter = (id: Id): number | undefined =>
      minted.get(id.writer.hex)?.find(([lo, hi]) => id.clock >= lo && id.clock <= hi)?.[2];
    const known = new Map<string, string | undefined>();
    const stated = [
      ...units.flatMap(({ op }) => Placing.ends(op)),
      ...regions.flatMap((op) => Placing.#spans(op)),
    ].filter((id): id is Id => id !== undefined && minter(id) === undefined);
    await Promise.all(stated.map(async (id) => known.set(id.key, await ids.key(id))));
    const done: (Interval | undefined | null)[] = units.map(() => null);
    const interval = (at: number, seen: Set<number>): Interval | undefined => {
      const held = done[at];
      if (held !== null && held !== undefined) return held;
      if (held === undefined || seen.has(at)) return undefined;
      seen.add(at);
      const unit = units[at];
      if (unit === undefined) return undefined;
      const [first, second] = Placing.ends(unit.op);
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
    const intervals = units.map((_, at) => interval(at, new Set()));
    const located = regions.flatMap((op): Interval[] => {
      const [a, b] = Placing.#spans(op);
      const [lo, hi] = [
        a === undefined ? undefined : known.get(a.key),
        b === undefined ? undefined : known.get(b.key),
      ];
      return lo === undefined || hi === undefined ? [] : [lo <= hi ? [lo, hi] : [hi, lo]];
    });
    const runs = merged([...located, ...intervals.filter((held) => held !== undefined)]);
    const solid = units.flatMap(({ op }, at): Interval[] => {
      const held = intervals[at];
      if (held === undefined) return [];
      return op.form.kind === "insert"
        ? [held]
        : [
            [held[0], held[0]],
            [held[1], held[1]],
          ];
    });
    for (const [lo, hi] of located) solid.push([lo, lo], [hi, hi]);
    const hits = runs.length === 0 ? [] : await tree.descend(runs, solid);
    await tree.load(hits);
    const groups: Hit[][] = [];
    for (const hit of hits) {
      const group = groups.at(-1);
      if (group !== undefined && group.at(-1)?.hi === hit.lo) group.push(hit);
      else groups.push([hit]);
    }
    const placing = new Placing(
      tree,
      units,
      intervals,
      groups.map((held) => ({
        hits: held,
        fragment: Fragment.load(held.map(({ body }) => body ?? '{"w":[],"r":[]}')),
        lo: held[0]?.lo ?? Keys.MIN,
        hi: held.at(-1)?.hi,
        offset: held[0]?.offset ?? 0,
        shown: held.reduce((sum, { vis }) => sum + vis, 0),
      })),
    );
    placing.#place();
    return placing;
  }

  /** {@link Written} */
  static async whole(this: void, ids: Ids, tree: Tree, units: readonly Unit[]): Promise<Placing> {
    const named = units
      .flatMap(({ op }) => Placing.ends(op))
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
    };
    const placing = new Placing(
      tree,
      units,
      units.map(() => [Keys.MIN, Keys.MAX] as const),
      [group],
    );
    placing.#place();
    return placing;
  }

  get fragment(): Fragment | undefined {
    return this.groups[0]?.fragment;
  }

  /** {@link Highest}: the ids the ops of `rows` look up, by key. */
  static named(this: void, rows: readonly ArrayBuffer[]): Set<string> {
    const named = new Set<string>();
    for (const row of rows)
      for (const op of Row.decode(Bytes.of(row)).ops)
        for (const id of Placing.ends(op)) if (id !== undefined) named.add(id.key);
    return named;
  }

  static ends(this: void, { form }: Op): readonly (Id | undefined)[] {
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
  static #anchored(this: void, fragment: Fragment, { form }: Op): boolean {
    if (form.kind !== "insert" || fragment.holds(form.first)) return true;
    return (
      (form.left === undefined || fragment.holds(form.left)) &&
      (form.right === undefined || fragment.holds(form.right))
    );
  }

  static #spans(this: void, op: Op): readonly (Id | undefined)[] {
    const { form } = op;
    return form.kind === "insert" ? [form.first, form.first.add(width(op) - 1)] : Placing.ends(op);
  }

  #place(): void {
    for (const [at, unit] of this.units.entries()) {
      const held = this.intervals[at];
      if (held === undefined) {
        if (unit.op.form.kind === "insert" || unit.op.form.kind === "delete") this.skipped++;
        continue;
      }
      const group = this.groups.find((candidate) => within(held, candidate));
      if (group === undefined) continue;
      if (!Placing.#anchored(group.fragment, unit.op)) {
        this.skipped++;
        continue;
      }
      Placing.put(group.fragment, unit);
    }
  }

  static put(this: void, fragment: Fragment, { op, row, index }: Unit): void {
    const { form } = op;
    const dot = { writer: row.writer.hex, counter: row.counter };
    const { knows } = View.authored(row);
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
    tree: Tree,
    hits: readonly Hit[],
    keep: Known,
    floor: Known,
    garbage: string[],
  ): Promise<void> {
    await tree.load(hits);
    for (const hit of hits) {
      const { runs } = Fragment.load([hit.body ?? EMPTY_PAGE]);
      const { body, n, vis, live } = Fragment.encode(runs, keep, floor);
      if (body === hit.body) continue;
      const id = await db.insert("fieldPages", { field, body });
      if (hit.id !== undefined) garbage.push(hit.id);
      hit.replace = [{ k: hit.k, id, n, vis, live }];
    }
  }

  /** {@link Rendered} */
  cuts(path: readonly string[], rich: boolean, before: Known, after: Known): Cut[] {
    const out: Cut[] = [];
    let shift = 0;
    for (const group of this.groups) {
      const [was, stretchedBefore, removed] = group.fragment.render(before);
      const [now, stretches] = group.fragment.render(after);
      const offset = group.offset + shift;
      shift += removed - group.shown;
      const unchanged =
        was === now && JSON.stringify(stretchedBefore) === JSON.stringify(stretches);
      if (unchanged) continue;
      if (rich)
        out.push({
          kind: "text",
          path: [...path],
          rich,
          offset,
          before: was,
          after: now,
          removed,
          marks: stretches.map(([from, to, key, value]) => ({ from, to, key, value })),
        });
      else {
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
        const lead = Scalars.count(was.slice(0, prefix));
        const gone = was.slice(prefix, was.length - suffix);
        out.push({
          kind: "text",
          path: [...path],
          rich,
          offset: offset + lead,
          before: gone,
          after: now.slice(prefix, now.length - suffix),
          removed: Scalars.count(gone),
        });
      }
    }
    return out;
  }

  async persist(
    db: MutationCtx["db"],
    field: string,
    slot: string,
    keep: Known,
    floor: Known,
    garbage: string[],
  ): Promise<Container> {
    for (const group of this.groups) {
      const pages = group.hits.map(() => [] as Run[]);
      let page = 0;
      for (const run of group.fragment.runs) {
        if (run.page >= 0) page = run.page;
        if (keep(run.writer, run.counter)) pages[page]?.push(run);
      }
      for (const [at, hit] of group.hits.entries()) {
        if (hit.stub === true) continue;
        const runs = pages[at] ?? [];
        const chunks = Placing.#chunks(runs);
        const keys = [hit.k];
        for (let part = 1; part < chunks.length; part++)
          keys.push(Keys.between(keys[part - 1] ?? hit.k, hit.hi));
        const encoded = chunks.map((chunk) => Fragment.encode(chunk, keep, floor));
        if (encoded.length === 1 && encoded[0]?.body === hit.body) continue;
        const entries: Entry[] = [];
        for (const [part, { body, n, vis, live }] of encoded.entries()) {
          const k = keys[part] ?? hit.k;
          const id = await db.insert("fieldPages", { field, body });
          entries.push({ k, id, n, vis, live });
          for (const run of chunks[part] ?? []) {
            const span = [run.first.clock, run.first.clock + run.len - 1] as const;
            const hex = run.first.writer.hex;
            if (run.placed) await Ids.add(db, field, hex, span, k);
            else if (part > 0) await Ids.move(db, field, hex, span, k);
          }
        }
        if (hit.id !== undefined) garbage.push(hit.id);
        hit.replace = entries;
      }
    }
    return await this.tree.rewrite(db, garbage, slot);
  }

  static #chunks(this: void, runs: readonly Run[]): Run[][] {
    let scalars = 0;
    for (const run of runs) if (!run.dead) scalars += run.len;
    if (runs.length <= 2 * RUNS && scalars <= 2 * TEXT) return [[...runs]];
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
      while (!run.dead && held + run.len > TEXT && run.len > 1) {
        const take = TEXT - held;
        if (take <= 0) {
          close();
          continue;
        }
        const first: Run = { ...run, len: take, text: Scalars.slice(run.text, 0, take) };
        chunk.push(first);
        run = {
          ...run,
          first: run.first.add(take),
          len: run.len - take,
          text: Scalars.slice(run.text, take),
          anchor: run.first.add(take - 1),
          side: "right",
        };
        close();
      }
      chunk.push(run);
      if (!run.dead) held += run.len;
      if (chunk.length >= RUNS || held >= TEXT) close();
    }
    if (chunk.length > 0) close();
    return chunks;
  }
}
