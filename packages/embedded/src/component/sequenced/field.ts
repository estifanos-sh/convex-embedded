import type { Op, Row } from "../../sequence/fold/row";
import type { Path } from "../../sequence/op";
import type { Kind } from "../../sequence/schema";
import type { Doc, MutationCtx, QueryCtx } from "../server";
import { EmbeddedInvariantError } from "../../lib/error";
import { type Cut, Cuts } from "./cut";
import { Ids } from "./ids";
import { Registers, type Write } from "./keyed";
import { Lists } from "./lists";
import { Log, type Logged, type Past } from "./log";
import { Placing, type Unit } from "./placing";
import { Routes, type Route } from "./route";
import { type Container, Tree } from "./tree";
import { View } from "./view";
import type {
  Containers,
  Exact,
  Forced,
  Rendered as RenderedLaw,
  Bounded,
  Root as RootLaw,
  Started,
  State,
} from "../../../../../docs/spec/fields/log.yaml";

const ORIGIN: Past = { ts: 0n, seq: 0 };

/** {@link Bounded} */
export const STATE_SCALARS = 2_097_152;

interface Routed {
  readonly route: Route;
  readonly units: Unit[];
  readonly regions: Op[];
}

/** {@link RootLaw}, {@link Containers} */
export class Field {
  private constructor(
    readonly db: QueryCtx["db"],
    readonly ref: string,
    readonly kind: Kind,
    readonly root: Doc<"fieldRoots"> | null,
    readonly rendered: Doc<"fieldRendered"> | null,
  ) {}

  static async open(this: void, db: QueryCtx["db"], ref: string, kind: Kind): Promise<Field> {
    const [root, rendered] = await Promise.all([
      db
        .query("fieldRoots")
        .withIndex("by_field", (q) => q.eq("field", ref))
        .unique(),
      db
        .query("fieldRendered")
        .withIndex("by_field", (q) => q.eq("field", ref))
        .unique(),
    ]);
    return new Field(db, ref, kind, root, rendered);
  }

  /** {@link Started} */
  static async start(this: void, db: MutationCtx["db"], ref: string): Promise<void> {
    const control = await db
      .query("fieldControl")
      .withIndex("by_field", (q) => q.eq("field", ref))
      .unique();
    if (control !== null) return;
    const empty = new View().bytes;
    await db.insert("fieldControl", { field: ref, term: 0 });
    await db.insert("fieldRoots", {
      field: ref,
      upTo: ORIGIN,
      state: empty,
      clocks: empty,
      counts: [],
      containers: [],
    });
    await db.insert("fieldRendered", { field: ref, above: empty });
  }

  get state(): View {
    return this.root === null ? new View() : View.decode(this.root.state);
  }

  get shown(): View {
    const { state, rendered } = this;
    return rendered === null ? state : state.union(View.decode(rendered.above));
  }

  get past(): Past {
    return this.root?.upTo ?? ORIGIN;
  }

  /** {@link State} */
  get scalars(): number {
    return (this.root?.containers ?? []).reduce(
      (sum, { entries }) => sum + entries.reduce((held, { n }) => held + n, 0),
      0,
    );
  }

  #ids(): Ids {
    const clocks = this.root === null ? new View() : View.decode(this.root.clocks);
    return new Ids(this.db, this.ref, new Map(clocks.held));
  }

  #tree(slot: string): Tree {
    const container = this.root?.containers.find((held) => held.slot === slot);
    return new Tree(this.db, this.ref, container);
  }

  #routes(rows: readonly Logged[], regions: readonly Row[]): Map<string, Routed> {
    const routes = new Map<string, Routed>();
    const routed = (route: Route): Routed => {
      const key = Routes.slot(route.path);
      const held = routes.get(key);
      if (held !== undefined) return held;
      const fresh: Routed = { route, units: [], regions: [] };
      routes.set(key, fresh);
      return fresh;
    };
    for (const { row } of rows)
      for (const [index, op] of row.ops.entries()) {
        const route = Routes.of(this.kind, op);
        if (route !== undefined) routed(route).units.push({ op, row, index });
      }
    for (const row of regions)
      for (const op of row.ops) {
        const route = Routes.of(this.kind, op);
        if (route !== undefined) routed(route).regions.push(op);
      }
    return routes;
  }

  /** {@link RenderedLaw}, {@link Forced} */
  async cuts(
    rows: readonly Logged[],
    regions: readonly Row[],
    before: View,
    after: View,
  ): Promise<Cut[]> {
    const out: Cut[] = [];
    const ids = this.#ids();
    const writes: Write[] = [];
    const differing: Write[] = [];
    for (const { route, units, regions: ops } of this.#routes(rows, regions).values()) {
      switch (route.kind) {
        case "text": {
          const path = Cuts.steps(route.path);
          const placing = await Placing.open(ids, this.#tree(Routes.slot(route.path)), units, ops);
          out.push(...placing.cuts(path, route.rich, before.knows, after.knows));
          break;
        }
        case "count":
          out.push({
            kind: "value",
            path: Cuts.steps(route.path),
            value: Number(this.#sum(route.path, units, regions, after)),
          });
          break;
        case "list": {
          const fold = await Lists.fold(this.db, this.ref, route.path, route.at, rows);
          out.push({
            kind: "value",
            path: Cuts.steps(route.path),
            value: Lists.value(fold, after.frontier),
          });
          break;
        }
        default:
          for (const { op, row, index } of units) {
            const write = Registers.write(route, op, row, index);
            if (write !== undefined) {
              writes.push(write);
              differing.push(write);
            }
          }
          for (const row of regions)
            for (const [index, op] of row.ops.entries()) {
              const held = Routes.of(this.kind, op);
              if (held === undefined || Routes.slot(held.path) !== Routes.slot(route.path))
                continue;
              const write = Registers.write(route, op, row, index);
              if (write !== undefined) differing.push(write);
            }
      }
    }
    out.push(...(await Registers.cuts(this.db, this.ref, differing, writes, after.knows)));
    return out;
  }

  /** {@link Exact} */
  #sum(path: Path, units: readonly Unit[], regions: readonly Row[], after: View): bigint {
    const slot = Routes.slot(path);
    const { state } = this;
    let sum = BigInt(this.root?.counts.find((held) => held.slot === slot)?.sum ?? "0");
    for (const { op, row } of units)
      if (
        op.form.kind === "count" &&
        after.knows(row.writer.hex, row.counter) &&
        !state.knows(row.writer.hex, row.counter)
      )
        sum += BigInt(op.form.diff);
    for (const row of regions)
      if (!after.knows(row.writer.hex, row.counter))
        for (const op of row.ops)
          if (op.form.kind === "count" && Routes.slot(op.path) === slot)
            sum -= BigInt(op.form.diff);
    return sum;
  }

  async view(after: View, own: readonly Row[], before = this.shown): Promise<Cut[]> {
    const { state } = this;
    const held = new Set(own.map(({ writer, counter }) => `${writer.hex}:${counter}`));
    const named = before.union(after);
    const tail = await Log.dots(this.db, this.ref, named.past(state));
    const rows = [
      ...tail.filter(({ row }) => !held.has(`${row.writer.hex}:${row.counter}`)),
      ...own.flatMap((row) =>
        named.knows(row.writer.hex, row.counter) ? [Log.own(row, row.counter)] : [],
      ),
    ];
    const excluded = state
      .past(after)
      .flatMap(([writer, low, high]) =>
        before.knows(writer, low + 1)
          ? [[writer, low, Math.min(high, before.get(writer))] as const]
          : [],
      );
    if (before.same(after)) return [];
    const regions = (await Log.dots(this.db, this.ref, excluded)).map(({ row }) => row);
    return await this.cuts(rows, regions, before, after);
  }

  /** {@link RootLaw} */
  async fold(db: MutationCtx["db"], slice: readonly Logged[]): Promise<Cut[]> {
    const { root, rendered } = this;
    if (root === null || rendered === null)
      throw new EmbeddedInvariantError("a fold of a field with no root");
    const before = this.shown;
    const keep = this.state;
    const clocks = View.decode(root.clocks);
    for (const { row } of slice) {
      keep.raise(row.writer.hex, row.counter);
      for (const op of row.ops)
        if (op.form.kind === "insert" && op.form.first.writer.bytes[0] === 0x01)
          clocks.raise(
            op.form.first.writer.hex,
            op.form.first.clock + Array.from(op.form.text).length - 1,
          );
    }
    const after = before.union(keep);
    const tail = await Log.dots(this.db, this.ref, before.past(keep));
    const rows = [...slice, ...tail];
    const ids = this.#ids();
    const cuts: Cut[] = [];
    const writes: Write[] = [];
    const containers = new Map<string, Container>(root.containers.map((held) => [held.slot, held]));
    const counts = new Map(root.counts.map(({ slot, sum }) => [slot, sum]));
    const differing: Write[] = [];
    const garbage: string[] = [];
    for (const { route, units } of this.#routes(rows, []).values()) {
      const slot = Routes.slot(route.path);
      const path = Cuts.steps(route.path);
      switch (route.kind) {
        case "text": {
          const placing = await Placing.open(ids, this.#tree(slot), units);
          cuts.push(...placing.cuts(path, route.rich, before.knows, after.knows));
          containers.set(slot, await placing.persist(db, this.ref, slot, keep.knows, garbage));
          break;
        }
        case "count": {
          cuts.push({
            kind: "value",
            path,
            value: Number(this.#sum(route.path, units, [], after)),
          });
          counts.set(slot, String(this.#sum(route.path, units, [], keep)));
          break;
        }
        case "list": {
          const fold = await Lists.fold(this.db, this.ref, route.path, route.at, rows);
          cuts.push({ kind: "value", path, value: Lists.value(fold, after.frontier) });
          for (const { row, seq } of slice) await Lists.store(db, this.ref, route.path, row, seq);
          break;
        }
        default:
          for (const { op, row, index } of units) {
            const write = Registers.write(route, op, row, index);
            if (write === undefined) continue;
            writes.push(write);
            differing.push(write);
          }
      }
    }
    cuts.push(...(await Registers.cuts(this.db, this.ref, differing, writes, after.knows)));
    await Registers.store(
      db,
      this.ref,
      writes.filter(
        ({ writer, counter }) => keep.knows(writer, counter) && !this.state.knows(writer, counter),
      ),
    );
    await Promise.all(garbage.flatMap((id) => Field.#gone(db, id)));
    const last = slice.at(-1);
    await db.patch("fieldRoots", root._id, {
      upTo: last === undefined ? root.upTo : { ts: last.ts, seq: last.seq },
      state: keep.bytes,
      clocks: clocks.bytes,
      counts: [...counts].map(([slot, sum]) => ({ slot, sum })),
      containers: [...containers.values()],
    });
    const above = new View(after.past(keep).map(([writer, , high]) => [writer, high] as const));
    if (View.decode(rendered.above).same(above)) return cuts;
    await db.patch("fieldRendered", rendered._id, { above: above.bytes });
    return cuts;
  }

  static #gone(this: void, db: MutationCtx["db"], id: string): Promise<void>[] {
    const page = db.normalizeId("fieldPages", id);
    if (page !== null) return [db.delete("fieldPages", page)];
    const node = db.normalizeId("fieldNodes", id);
    return node === null ? [] : [db.delete("fieldNodes", node)];
  }

  async raise(db: MutationCtx["db"], counted: readonly Row[]): Promise<void> {
    const { rendered } = this;
    if (rendered === null) throw new EmbeddedInvariantError("a push raising a field with no root");
    const above = View.decode(rendered.above);
    for (const { writer, counter } of counted) above.raise(writer.hex, counter);
    await db.patch("fieldRendered", rendered._id, { above: above.bytes });
  }

  async tail(view: View): Promise<Logged[]> {
    return await Log.dots(this.db, this.ref, view.past(this.state));
  }

  tree(slot: string): Tree {
    return this.#tree(slot);
  }
}
