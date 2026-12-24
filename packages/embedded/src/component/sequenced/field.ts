import { Rows } from "../../lib/rows";
import { ConvexError, type Value } from "convex/values";

import { type Id } from "../../sequence/id";
import { REPLICA } from "../../sequence/writer";
import { Writer } from "../../sequence/writer";
import { Row, opRun } from "../../sequence/fold/row";
import type { Path } from "../../sequence/op";
import type { Kind } from "../../sequence/schema";
import type { Doc, MutationCtx, QueryCtx } from "../server";
import { compare } from "../../lib/compare";
import { EmbeddedInvariantError } from "../../lib/error";
import { record } from "../../lib/record";
import type { Absorbed } from "./absorbed";
import { arrayBuffer } from "./bytes";
import { Controls } from "./controls";
import { type Cut, pathSteps, presentValue, splicedCuts } from "./cut";
import { Ids } from "./ids";
import { Registers, registerWrite, storeWrites, type Write } from "./keyed";
import { type Read, foldList, listValue, settleList } from "./lists";
import {
  type Logged,
  ORIGIN,
  type Past,
  OWN,
  logDigested,
  logDots,
  logEarliest,
  logFlagged,
  logDot,
  logNamed,
  logPast,
  logRanged,
  logStamped,
  ownLogged,
  pastOrder,
  shownLog,
} from "./log";
import { Newest } from "./newest";
import { PAGE_SCALARS, Placer, type Unit } from "./placed";
import { Ranks } from "./ranks";
import {
  type Route,
  PRESENCE_SLOT,
  declaredKind,
  pathSlot,
  reachedSlots,
  routeOf,
  slotKeys,
  textRoute,
} from "./route";
import { type Container, type Read as TreeRead, Tree } from "./tree";
import { Tail } from "./tail";
import { View } from "./view";
import type {
  Adopted,
  Born,
  Bounded,
  Containers,
  Control,
  Dead,
  Exact,
  Hold,
  Listed,
  Located,
  Moved,
  Reads,
  Released,
  Removed,
  Rendered as RenderedLaw,
  Root as RootLaw,
  Settled,
  Shown,
  Split,
  Started,
  State,
  Stated,
  Unplaced,
} from "../../../../../docs/spec/fields/log.yaml";
import type { Omitted, Unwritten } from "../../../../../docs/spec/fields/kinds.yaml";
import type { Marks } from "../../../../../docs/spec/fields/conflicts.yaml";
import type { Floor as FloorLaw } from "../../../../../docs/spec/fields/merge.yaml";

/** {@link Control} */
export interface Owner {
  readonly table: string;
  readonly rowId: string;
  readonly name: string;
}

/** {@link Bounded} */
export const STATE_SCALARS = 2_097_152;

const BURY_PAGES = 64;

interface Routed {
  readonly route: Route;
  readonly units: Unit[];
}

/** {@link RootLaw}, {@link Containers} */
class UnplacedRow extends ConvexError<{ code: string; message: string }> {
  constructor() {
    super({
      code: "EMBEDDED_INVALID_ARGUMENT",
      message: "a row names an id its frontier does not hold",
    });
  }
}

export class Field {
  readonly #pages: TreeRead;
  #viewing: Ids | undefined;
  #folded: Container[] | undefined;
  readonly #read = new Rows<Logged[]>();
  /** {@link Shown} */
  #shown: { kind: "unread"; snapshot: bigint; flagged: Map<string, number> } | { kind: "read" } = {
    kind: "read",
  };
  #known: View | undefined;
  readonly lists: Read;

  private constructor(
    readonly db: QueryCtx["db"],
    readonly ref: string,
    readonly kind: Kind,
    readonly root: Doc<"fieldRoots"> | null,
    readonly rendered: Doc<"fieldRendered"> | null,
    readonly tail: Tail,
    readonly entered: boolean,
    pages: TreeRead = { nodes: new Map(), bodies: new Map() },
  ) {
    this.#pages = pages;
    this.lists = { held: tail.seeds, marks: tail.marks, tail };
  }

  /** {@link Settled} */
  again(): Field {
    return new Field(
      this.db,
      this.ref,
      this.kind,
      this.root,
      this.rendered,
      Tail.decode(this.tail.wire),
      this.entered,
      this.#pages,
    );
  }

  /** {@link Hold} {@link Started} */
  static async open(
    this: void,
    db: QueryCtx["db"],
    ref: string,
    kind: Kind,
    snapshot: bigint,
    tail = new Tail(),
    entered = true,
    started?: ReadonlySet<string>,
  ): Promise<Field> {
    const { root, rendered } =
      started?.has(ref) === false
        ? { root: null, rendered: null }
        : await Field.caught(db, ref, snapshot, tail);
    return new Field(db, ref, kind, root, rendered, tail, entered);
  }

  /** {@link Shown} */
  static async settle(
    this: void,
    db: QueryCtx["db"],
    ref: string,
    kind: Kind,
    snapshot: bigint,
  ): Promise<Field> {
    const { root, rendered } = await Field.#found(db, ref);
    const tail = new Tail();
    if (root !== null && rendered !== null) {
      const at = typeof root.at === "bigint" ? root.at : undefined;
      const digest = await logDigested(db, ref, logPast(root.upTo), at, snapshot);
      if (digest !== undefined) tail.rendered(digest);
    }
    const field = new Field(db, ref, kind, root, rendered, tail, true);
    field.#shown = { kind: "unread", snapshot, flagged: new Map() };
    return field;
  }

  /** {@link Shown}, {@link Snapshot} */
  static async caught(
    this: void,
    db: QueryCtx["db"],
    ref: string,
    snapshot: bigint,
    tail: Tail,
  ): Promise<{ root: Doc<"fieldRoots"> | null; rendered: Doc<"fieldRendered"> | null }> {
    const found = await Field.#found(db, ref);
    await Field.#shows(db, ref, found, snapshot, tail);
    return found;
  }

  static async #found(
    this: void,
    db: QueryCtx["db"],
    ref: string,
  ): Promise<{ root: Doc<"fieldRoots"> | null; rendered: Doc<"fieldRendered"> | null }> {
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
    return { root, rendered };
  }

  static async #shows(
    this: void,
    db: QueryCtx["db"],
    ref: string,
    { root, rendered }: { root: Doc<"fieldRoots"> | null; rendered: Doc<"fieldRendered"> | null },
    snapshot: bigint,
    tail: Tail,
  ): Promise<void> {
    if (root === null || rendered === null) return;
    const { at } = root;
    const cursor = logPast(root.upTo);
    await tail.open(
      View.decode(root.state),
      View.decode(rendered.shown),
      typeof at === "bigint" ? at : undefined,
      snapshot,
      async (after) =>
        await shownLog(
          db,
          ref,
          after === undefined || after < cursor.ts ? cursor : after,
          snapshot,
        ),
    );
  }

  /** {@link Shown} */
  async knows({ row, rendered }: Logged): Promise<boolean> {
    const writer = row.writer.hex;
    this.#known ??= this.shown;
    if (rendered === true || this.#known.knows(writer, row.counter)) return true;
    if (this.#shown.kind === "read") return false;
    const { flagged } = this.#shown;
    const last = flagged.get(writer) ?? (await logFlagged(this.db, this.ref, writer));
    flagged.set(writer, last);
    return last >= row.counter;
  }

  /** {@link Started} */
  static async start(
    this: void,
    db: MutationCtx["db"],
    ref: string,
    { table, rowId, name }: Owner,
  ): Promise<boolean> {
    const control = await db
      .query("fieldControl")
      .withIndex("by_field", (q) => q.eq("field", ref))
      .unique();
    if (control !== null) return false;
    const empty = new View().bytes;
    const kept = await db
      .query("fieldClocks")
      .withIndex("by_field", (q) => q.eq("field", ref))
      .unique();
    const clocks = new View();
    if (kept !== null) {
      clocks.raise(Writer.deployment().hex, kept.clock);
      await db.delete(kept._id);
    }
    await db.insert("fieldControl", { field: ref, table, rowId, name });
    if ((await new Controls(db).row(table, rowId)) === null)
      await db.insert("rowControls", { table, rowId, term: 0, link: { kind: "idle" } });
    await db.insert("fieldRoots", {
      field: ref,
      upTo: ORIGIN,
      state: empty,
      clocks: clocks.bytes,
      counts: [],
      containers: [],
    });
    await db.insert("fieldRendered", { field: ref, shown: empty });
    await db.insert("fieldLive", { field: ref });
    return true;
  }

  /** {@link Moved} */
  get #paged(): boolean {
    return this.kind.kind === "text" || this.kind.kind === "rich";
  }

  get state(): View {
    return this.root === null ? new View() : View.decode(this.root.state);
  }

  /** {@link RenderedLaw}, {@link Shown} */
  get shown(): View {
    const { state, rendered, tail } = this;
    const shown = state.union(tail.shown);
    return rendered === null ? shown : shown.union(View.decode(rendered.shown));
  }

  /** {@link Adopted} */
  get digest(): string | undefined {
    return this.tail.digest ?? this.root?.digest;
  }

  get past(): Past {
    return this.root === null ? ORIGIN : logPast(this.root.upTo);
  }

  /** {@link State} */
  get scalars(): number {
    return (this.root?.containers ?? []).reduce(
      (sum, { entries }) => sum + entries.reduce((held, { n, live }) => held + (live ?? n), 0),
      0,
    );
  }

  /** {@link Dead} */
  get floor(): View {
    return this.root?.floor === undefined ? new View() : View.decode(this.root.floor);
  }

  /** {@link Listed} */
  get seeded(): View {
    return this.root?.seeded === undefined ? new View() : View.decode(this.root.seeded);
  }

  /** {@link Dead}, {@link Listed} */
  below(stated: View, ranged: boolean): boolean {
    return this.floor.past(stated).length > 0 || (ranged && this.seeded.past(stated).length > 0);
  }

  /** {@link Reads} {@link Dead} {@link Listed} {@link Unplaced} */
  async head(
    writer: string,
    counter: number,
    pushed?: Row,
  ): Promise<{ view: View; cuts: Cut[] } | undefined> {
    const stated = pushed === undefined ? undefined : new View(pushed.frontier);
    if (pushed !== undefined && stated !== undefined && this.below(stated, logRanged(pushed)))
      return undefined;
    const view = this.shown;
    view.raise(writer, stated === undefined ? counter - 1 : stated.get(writer));
    const cuts = await this.through(view, undefined, writer);
    return cuts === undefined ? undefined : { view, cuts };
  }

  /** {@link Dead}, {@link Released} */
  get burying(): boolean {
    const { root } = this;
    return root !== null && Field.#buries(root, this.#folded ?? root.containers);
  }

  /** {@link Split}, {@link Dead}, {@link Control} */
  static stepping(this: void, root: Doc<"fieldRoots">): boolean {
    return (root.moving?.length ?? 0) > 0 || Field.#buries(root, root.containers);
  }

  /** {@link Dead}, {@link Released} */
  static #buries(this: void, root: Doc<"fieldRoots">, containers: readonly Container[]): boolean {
    const deleted = containers.reduce(
      (sum, { entries }) =>
        sum + entries.reduce((held, { n, live, vis }) => held + (live ?? n) - vis, 0),
      0,
    );
    return (
      root.reclaim?.kind === "paused" ||
      deleted >= 2 * (root.remainder ?? 0) + PAGE_SCALARS ||
      (root.reclaim?.kind === "pinned" &&
        root.reclaim.pinners.length === 0 &&
        (root.remainder ?? 0) >= PAGE_SCALARS)
    );
  }

  /** {@link FloorLaw}, {@link Released} */
  async #meet(): Promise<{ floor: View; latest: Map<string, View> }> {
    const { state } = this;
    const deployment = Writer.deployment().hex;
    let floor: View | undefined;
    const latest = new Map<string, View>();
    for (const [writer] of this.shown.held) {
      if (writer === deployment) continue;
      const counter = state.get(writer);
      const doc = await this.db
        .query("fieldLog")
        .withIndex("by_dot", (q) =>
          counter === 0
            ? q.eq("field", this.ref).eq("writer", writer)
            : q.eq("field", this.ref).eq("writer", writer).lte("counter", counter),
        )
        .order(counter === 0 ? "asc" : "desc")
        .first();
      if (doc === null) continue;
      const authored = View.authored(Row.decode(new Uint8Array(doc.row)));
      latest.set(writer, authored);
      floor =
        floor === undefined
          ? authored
          : new View(floor.held.map(([named, at]) => [named, Math.min(at, authored.get(named))]));
    }
    return {
      floor:
        floor === undefined
          ? state
          : new View(floor.held.map(([named, at]) => [named, Math.min(at, state.get(named))])),
      latest,
    };
  }

  /** {@link Dead}, {@link Released} */
  async bury(db: MutationCtx["db"]): Promise<boolean> {
    const { root } = this;
    if (root === null) return false;
    const paused = root.reclaim?.kind === "paused" ? root.reclaim : undefined;
    const met = paused === undefined ? await this.#meet() : undefined;
    const floor = met === undefined ? this.floor : this.floor.union(met.floor);
    const deleted = paused === undefined ? new View() : View.decode(paused.deleted);
    const { knows: keep } = this.state;
    const containers = new Map(root.containers.map((held) => [held.slot, held]));
    const order = [...containers.keys()].sort();
    const garbage: string[] = [];
    let left = BURY_PAGES;
    let next: { slot: string; after: string; deleted: ArrayBuffer } | undefined;
    for (const slot of order) {
      if (paused !== undefined && slot < paused.slot) continue;
      const tree = this.#tree(slot);
      const after = paused?.slot === slot ? paused.after : "";
      const hits = await tree.buried(after, left);
      await Placer.bury(db, this.ref, slot, tree, hits, keep, floor.knows, garbage, deleted);
      left -= hits.length;
      containers.set(slot, await tree.rewrite(db, garbage, slot));
      const last = hits.at(-1);
      if (left <= 0 && last !== undefined) {
        next = { slot, after: last.k, deleted: deleted.bytes };
        break;
      }
    }
    await Promise.all(garbage.flatMap((id) => Field.#gone(db, id)));
    const held = [...containers.values()];
    const { reclaim: _reclaim, ...rest } = root;
    const remainder =
      next === undefined
        ? held.reduce(
            (sum, { entries }) =>
              sum + entries.reduce((part, { n, live, vis }) => part + (live ?? n) - vis, 0),
            0,
          )
        : (root.remainder ?? 0);
    const latest =
      next !== undefined || remainder < PAGE_SCALARS
        ? undefined
        : (met ?? (await this.#meet())).latest;
    const pinners =
      latest === undefined
        ? undefined
        : [...latest].flatMap(([writer, authored]) =>
            deleted.past(authored).length > 0 ? [writer] : [],
          );
    const pins =
      pinners === undefined || (pinners.length === 0 && deleted.past(floor).length === 0)
        ? undefined
        : { kind: "pinned" as const, deleted: deleted.bytes, pinners };
    const reclaim = next === undefined ? pins : { kind: "paused" as const, ...next };
    await db.replace("fieldRoots", root._id, {
      ...rest,
      ...(reclaim === undefined ? {} : { reclaim }),
      containers: held,
      floor: floor.bytes,
      ...(floor.same(this.floor) ? {} : { floored: db.vars.commitTs }),
      remainder,
    });
    return next !== undefined;
  }

  #ids(known?: Map<string, string | undefined>): Ids {
    const clocks = this.root === null ? new View() : View.decode(this.root.clocks);
    return new Ids(this.db, this.ref, new Map(clocks.held), new Set(this.root?.moving), known);
  }

  /** {@link Split} */
  get moving(): boolean {
    return (this.root?.moving?.length ?? 0) > 0;
  }

  /** {@link Split} */
  async file(db: MutationCtx["db"]): Promise<void> {
    const { root } = this;
    const [from, ...rest] = root?.moving ?? [];
    if (root === null || from === undefined) return;
    await this.#ids().file(db, from);
    await db.patch("fieldRoots", root._id, { moving: rest.length === 0 ? undefined : rest });
  }

  #tree(slot: string): Tree {
    const container = this.root?.containers.find((held) => held.slot === slot);
    return new Tree(this.db, this.ref, container, this.#pages);
  }

  #routes(rows: readonly Logged[], regions: readonly Row[], moving = false): Map<string, Routed> {
    const routes = new Map<string, Routed>();
    const routed = (route: Route): Routed => {
      const key = pathSlot(route.path);
      const held = routes.get(key);
      if (held !== undefined) return held;
      const fresh: Routed = { route, units: [] };
      routes.set(key, fresh);
      return fresh;
    };
    for (const { row, ts, seq } of rows)
      for (const [index, op] of row.ops.entries()) {
        const route = routeOf(this.kind, op);
        if (route !== undefined) routed(route).units.push({ op, row, index, at: { ts, seq } });
      }
    for (const row of regions)
      for (const op of row.ops) {
        const route = routeOf(this.kind, op);
        if (route !== undefined) routed(route);
      }
    if (moving && this.#paged) routed({ kind: "text", path: [], rich: this.kind.kind === "rich" });
    for (const slot of this.tail.absorbed.keys()) {
      const route = textRoute(this.kind, slot);
      if (route !== undefined) routed(route);
    }
    return routes;
  }

  /** {@link RenderedLaw} {@link Settled}  {@link Marks} */
  async cuts(
    rows: readonly Logged[],
    regions: readonly Row[],
    steps: readonly (readonly [View, View])[],
    stood?: View,
    since?: bigint,
    own?: string,
    placed: (placing: Placer) => void = Field.#placed,
    beside: readonly Logged[] = [],
  ): Promise<Cut[][]> {
    const out = steps.map((): Cut[] => []);
    const ids = (this.#viewing ??= this.#ids(this.tail.keys));
    const writes: Write[] = [];
    const differing: Write[] = [];
    const routes = this.#routes(rows, regions, since !== undefined);
    const unshown = beside.length === 0 ? undefined : this.#routes(beside, []);
    const named = steps.reduce(
      (held, [before, after]) => held.union(before).union(after),
      new View(),
    );
    for (const { route, units } of routes.values()) {
      switch (route.kind) {
        case "text": {
          const path = pathSteps(route.path);
          const slot = pathSlot(route.path);
          const under = unshown?.get(slot)?.units ?? [];
          const placing = await Placer.open(
            ids,
            this.#tree(slot),
            under.length === 0 ? units : [...units, ...under].sort((a, b) => pastOrder(a.at, b.at)),
            since,
            this.#absorbed(slot, ...steps.flat()),
          );
          placed(placing);
          for (const [at, [before, after]] of steps.entries())
            if (!before.same(after))
              out[at]?.push(...placing.cuts(path, route.rich, before, after));
          const bounds = this.#absorbing(slot, named, rows);
          if (bounds !== undefined)
            this.tail.absorb(placing.absorbed(slot, bounds, this.state, this.shown, own));
          break;
        }
        case "count":
          for (const [at, [, after]] of steps.entries())
            out[at]?.push({
              kind: "value",
              path: pathSteps(route.path),
              value: Number(this.#sum(route.path, units, regions, after)),
            });
          break;
        case "list": {
          for (const [at, [before, after]] of steps.entries()) {
            const fold = await foldList(
              this.db,
              this.ref,
              route.path,
              route.at,
              rows,
              this.lists,
              stood ?? after,
            ).catch(Field.#unheld);
            out[at]?.push(
              ...splicedCuts(
                pathSteps(route.path),
                listValue(fold, before.frontier),
                listValue(fold, after.frontier),
              ),
            );
          }
          break;
        }
        default:
          for (const { op, row, index } of units) {
            const write = registerWrite(route, op, row, index);
            if (write !== undefined) {
              writes.push(write);
              differing.push(write);
            }
          }
          for (const row of regions)
            for (const [index, op] of row.ops.entries()) {
              const held = routeOf(this.kind, op);
              if (held === undefined || pathSlot(held.path) !== pathSlot(route.path)) continue;
              const write = registerWrite(route, op, row, index);
              if (write !== undefined) differing.push(write);
            }
      }
    }
    const plain = await this.#plain(Field.#plainly(differing), rows);
    const answered: Cut[][] = [];
    for (const [at, [before, after]] of steps.entries()) {
      if (before.same(after)) {
        answered.push([]);
        continue;
      }
      const newest = new Newest(writes, after.knows);
      const [unreached, omitted, presence] = await Promise.all([
        new Registers(this.db, this.ref, this.past)
          .cuts(plain, newest)
          .then(
            async (cuts) =>
              await this.#unreached([...(out[at] ?? []), ...cuts], regions, rows, after),
          ),
        this.#omitted(routes.values(), differing, newest),
        this.#presence(differing, newest),
      ]);
      answered.push([...unreached, ...omitted, ...presence]);
    }
    return answered;
  }

  /** {@link Settled} */
  #absorbed(slot: string, ...views: readonly View[]): Absorbed | undefined {
    const held = this.tail.absorbed.get(slot)?.past(this.state);
    for (const view of views) held?.asked(view);
    return held;
  }

  /** {@link Settled} */
  #absorbing(
    slot: string,
    named: View,
    placed: readonly Logged[],
  ): readonly [View, View] | undefined {
    const held = this.tail.absorbed.get(slot);
    const own = new Map<string, Map<number, Logged>>();
    for (const logged of this.tail.held) {
      const { hex } = logged.row.writer;
      const rows = own.get(hex) ?? new Map<number, Logged>();
      rows.set(logged.row.counter, logged);
      own.set(hex, rows);
    }
    const after = held?.after.copy ?? new View();
    const through = held?.through.copy ?? new View();
    let moved = false;
    const latest = new View();
    for (const { row } of [...this.tail.held, ...placed]) latest.raise(row.writer.hex, row.counter);
    for (const [writer, rows] of own) {
      if (through.get(writer) === 0) after.raise(writer, Math.min(...rows.keys()) - 1);
      const cap = Math.min(latest.get(writer) - 2, named.get(writer));
      let to = Math.max(after.get(writer), through.get(writer));
      for (; to < cap; to++) {
        const next = rows.get(to + 1);
        if (
          next === undefined ||
          next.refused ||
          !next.row.ops.every((op) => routeOf(this.kind, op)?.kind === "text")
        )
          break;
      }
      if (to <= through.get(writer)) continue;
      through.raise(writer, to);
      moved = true;
    }
    return moved ? [after, through] : undefined;
  }

  static #plainly(this: void, writes: readonly Write[]): Write[] {
    return writes.filter(({ slot }) => slot !== PRESENCE_SLOT);
  }

  /** {@link Removed} */
  async #presence(differing: readonly Write[], newest: Newest): Promise<Cut[]> {
    if (this.root?.removed !== true && differing.every(({ slot }) => slot !== PRESENCE_SLOT))
      return [];
    const present = await new Registers(this.db, this.ref, this.past).present(newest);
    return [{ kind: "presence", path: [], present: present !== false, field: this.kind }];
  }

  /** {@link Omitted} */
  async #omitted(
    routes: Iterable<Routed>,
    differing: readonly Write[],
    newest: Newest,
  ): Promise<Cut[]> {
    const keys = new Rows<{ path: Path; key: string }>();
    const hold = (path: Path, key: string): void => {
      keys.set(pathSlot(path), key, { path, key });
    };
    for (const { route, key } of differing) if (route.kind === "map") hold(route.path, key);
    for (const { route } of routes)
      for (const [depth, step] of route.path.entries())
        if ("key" in step) hold(route.path.slice(0, depth), step.key);
    const declared = [...keys.entries()]
      .map(([, , held]) => held)
      .sort((a, b) => b.path.length - a.path.length)
      .flatMap(({ path, key }) => {
        const kind = declaredKind(this.kind, path, key);
        return kind === undefined ? [] : [{ path, key, kind }];
      });
    const present = await Promise.all(
      declared.map(
        async ({ path, key }) =>
          await new Registers(this.db, this.ref, this.past).set({ kind: "map", path }, key, newest),
      ),
    );
    return declared.flatMap(({ path, key, kind }, at): Cut[] => {
      const held = present[at];
      return held === undefined
        ? []
        : [{ kind: "presence", path: [...pathSteps(path), key], present: held, field: kind }];
    });
  }

  /** {@link Removed} */
  async presented(value: Value | undefined, rows: readonly Logged[]): Promise<Value | undefined> {
    const writes = this.#routed(rows).filter(({ slot }) => slot === PRESENCE_SLOT);
    if (this.root?.removed !== true && writes.length === 0) return value;
    const present = await new Registers(this.db, this.ref, this.past).present(
      new Newest(writes, this.shown.knows),
    );
    return presentValue(this.kind, value, present !== false);
  }

  #routed(rows: readonly Logged[]): Write[] {
    return rows.flatMap(({ row }) =>
      row.ops.flatMap((op, index) => {
        const route = routeOf(this.kind, op);
        const write = route === undefined ? undefined : registerWrite(route, op, row, index);
        return write === undefined ? [] : [write];
      }),
    );
  }

  /** {@link Unwritten} */
  async #unreached(
    cuts: readonly Cut[],
    regions: readonly Row[],
    rows: readonly Logged[],
    after: View,
  ): Promise<Cut[]> {
    const slots = new Set(
      regions.flatMap(({ ops }) => ops.flatMap((op) => reachedSlots(this.kind, op))),
    );
    const gone = new Map<string, Promise<string[] | undefined>>();
    for (const slot of slots) {
      const path = slotKeys(slot);
      const above: Promise<string[] | undefined>[] = [];
      for (let depth = 1; depth < path.length; depth++) {
        const held = gone.get(JSON.stringify(path.slice(0, depth)));
        if (held !== undefined) above.push(held);
      }
      gone.set(
        slot,
        Promise.all(above).then(async (held) =>
          held.some((under) => under !== undefined) || (await this.#reachedAt(slot, rows, after))
            ? undefined
            : path,
        ),
      );
    }
    let out = [...cuts];
    for (const path of await Promise.all(gone.values())) {
      const key = path?.at(-1);
      if (path === undefined || key === undefined) continue;
      out = out.filter((cut) => !path.every((step, at) => cut.path[at] === step));
      out.push({ kind: "key", path: path.slice(0, -1), key });
    }
    return out;
  }

  async #reachedAt(slot: string, rows: readonly Logged[], after: View): Promise<boolean> {
    for (const [held, absorbed] of this.tail.absorbed) {
      const keys = slotKeys(held);
      if (
        keys.some((_, depth) => JSON.stringify(keys.slice(0, depth + 1)) === slot) &&
        absorbed.past(this.state).reached(after.knows)
      )
        return true;
    }
    for (const { row } of rows)
      if (
        after.knows(row.writer.hex, row.counter) &&
        row.ops.some((op) => reachedSlots(this.kind, op).includes(slot))
      )
        return true;
    for await (const { writer, counter } of this.db
      .query("fieldReached")
      .withIndex("by_slot", (q) => q.eq("field", this.ref).eq("slot", slot)))
      if (after.knows(writer, counter)) return true;
    return false;
  }

  /** {@link Unwritten} */
  async #reach(db: MutationCtx["db"], slice: readonly Logged[]): Promise<void> {
    const seen = new Rows<true>();
    for (const { row } of slice)
      for (const op of row.ops)
        for (const slot of reachedSlots(this.kind, op)) {
          const writer = row.writer.hex;
          if (seen.has(slot, writer)) continue;
          seen.set(slot, writer, true);
          const known = await db
            .query("fieldReached")
            .withIndex("by_slot", (q) =>
              q.eq("field", this.ref).eq("slot", slot).eq("writer", writer),
            )
            .first();
          if (known === null)
            await db.insert("fieldReached", {
              field: this.ref,
              slot,
              writer,
              counter: row.counter,
            });
        }
  }

  /** {@link Unwritten} */
  async #plain(differing: readonly Write[], rows: readonly Logged[]): Promise<Write[]> {
    const kept = await Promise.all(
      differing.map(async ({ route, key }) =>
        route.kind !== "map" || declaredKind(this.kind, route.path, key) === undefined
          ? true
          : !(await this.reached([...route.path, { key }], rows)),
      ),
    );
    return differing.filter((_, at) => kept[at] === true);
  }

  /** {@link Unwritten} */
  async reached(path: Path, rows: readonly Logged[]): Promise<boolean> {
    const slot = pathSlot(path);
    const prefix = slot.slice(0, -1);
    const under = (held: string): boolean => held === slot || held.startsWith(`${prefix},`);
    if (rows.some(({ row }) => row.ops.some((op) => under(pathSlot(op.path))))) return true;
    if ([...this.tail.absorbed.keys()].some(under)) return true;
    if (this.root?.containers.some((held) => under(held.slot)) === true) return true;
    if (this.root?.counts.some((held) => under(held.slot)) === true) return true;
    const end = `${prefix}\uffff`;
    const [keyed, listed] = await Promise.all([
      this.db
        .query("fieldKeys")
        .withIndex("by_key", (q) => q.eq("field", this.ref).gte("slot", prefix).lt("slot", end))
        .first(),
      this.db
        .query("fieldLists")
        .withIndex("by_cursor", (q) => q.eq("field", this.ref).gte("slot", prefix).lt("slot", end))
        .first(),
    ]);
    return keyed !== null || listed !== null;
  }

  /** {@link Unplaced} */
  static #placed(this: void, { skipped }: Placer): void {
    if (skipped.size > 0) throw new UnplacedRow();
  }

  /** {@link Unplaced} */
  static #unheld(this: void, error: unknown): never {
    if (error instanceof ConvexError && record(error.data)?.code === "EMBEDDED_INVALID_ARGUMENT")
      throw new UnplacedRow();
    throw error;
  }

  /** {@link Unplaced} */
  async through(after: View, pending?: Row, own = pending?.writer.hex): Promise<Cut[] | undefined> {
    try {
      return await this.view(after, pending, this.shown, own);
    } catch (error) {
      if (error instanceof UnplacedRow) return undefined;
      throw error;
    }
  }

  /** {@link Settled} {@link Unplaced} */
  async walk(
    steps: readonly (readonly [View, View])[],
    own?: string,
  ): Promise<{ cuts: Cut[][]; chained: boolean; unplaced?: number }> {
    const named = steps.reduce(
      (held, [before, after]) => held.union(before).union(after),
      new View(),
    );
    const taken = await this.tail.take(
      named.past(this.state),
      this.entered,
      this.shown,
      async (missing) => logDots(this.db, this.ref, missing),
    );
    const least = new View(
      named.held.map(([writer, counter]) => [
        writer,
        steps.reduce(
          (low, [before, after]) => Math.min(low, before.get(writer), after.get(writer)),
          counter,
        ),
      ]),
    );
    const { moved, since } = await this.#moved(named, least);
    const regions = this.#paged ? [] : moved.map(({ row }) => row);
    if (
      this.root?.removed === true ||
      [...this.#routes(taken, regions, since !== undefined).values()].some(
        ({ route }) => route.kind !== "text",
      )
    ) {
      const cuts: Cut[][] = [];
      for (const [at, [, after]] of steps.entries()) {
        const cut = await this.through(after, undefined, own);
        if (cut === undefined) return { cuts, chained: false, unplaced: at };
        cuts.push(cut);
      }
      return { cuts, chained: false };
    }
    const skipped = new Map<string, number>();
    const cuts = await this.cuts(
      taken,
      regions,
      steps,
      undefined,
      since,
      own,
      (placing) => {
        for (const [writer, counter] of placing.skipped)
          if (named.knows(writer, counter))
            skipped.set(writer, Math.min(skipped.get(writer) ?? counter, counter));
      },
      await this.#beside(taken, named),
    );
    if (skipped.size === 0) return { cuts, chained: true };
    const unplaced = Math.max(
      0,
      steps.findIndex(([, after]) =>
        [...skipped].some(([writer, counter]) => after.knows(writer, counter)),
      ),
    );
    return { cuts: cuts.slice(0, unplaced), chained: true, unplaced };
  }

  /** {@link Stated} */
  async unstated(after: View, writer: string): Promise<boolean> {
    const { shown } = this;
    for (const [named, counter] of after.held)
      if (named !== writer && counter > shown.get(named))
        if ((await logDot(this.db, this.ref, named, counter)) === null) return true;
    return false;
  }

  /** {@link Adopted} */
  sum(path: Path, units: readonly Unit[], after: View): number {
    return Number(this.#sum(path, units, [], after));
  }

  /** {@link Exact} */
  #sum(path: Path, units: readonly Unit[], regions: readonly Row[], after: View): bigint {
    const slot = pathSlot(path);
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
          if (op.form.kind === "count" && pathSlot(op.path) === slot) sum -= BigInt(op.form.diff);
    return sum;
  }

  /** {@link Hold} */
  async view(
    after: View,
    pending?: Row,
    before = this.shown,
    own = pending?.writer.hex,
  ): Promise<Cut[]> {
    const { state } = this;
    if (before.same(after)) return [];
    const named = before.union(after);
    const ranges = named
      .past(state)
      .flatMap(([writer, low, high]) =>
        pending === undefined || writer !== pending.writer.hex || high !== pending.counter
          ? [[writer, low, high] as const]
          : low < high - 1
            ? [[writer, low, high - 1] as const]
            : [],
      );
    const taken = await this.tail.take(ranges, this.entered, this.shown, async (missing) =>
      logDots(this.db, this.ref, missing),
    );
    const rows =
      pending === undefined || !named.knows(pending.writer.hex, pending.counter)
        ? taken
        : [...taken, ownLogged(pending, Number.MAX_SAFE_INTEGER)];
    const { moved, since } = await this.#moved(before, after);
    const regions = this.#paged ? [] : moved.map(({ row }) => row);
    const stated = pending === undefined ? undefined : new View(pending.frontier);
    const behind =
      pending !== undefined && stated !== undefined && this.below(stated, logRanged(pending));
    const [cuts = []] = await this.cuts(
      rows,
      regions,
      [[before, after]],
      behind ? stated : after,
      since,
      own,
      ({ skipped }) => {
        for (const [writer, counter] of skipped)
          if (named.knows(writer, counter)) throw new UnplacedRow();
      },
      await this.#beside(rows, named),
    );
    return cuts;
  }

  /** {@link Marks} */
  async #beside(rows: readonly Logged[], named: View): Promise<Logged[]> {
    const seen = new View();
    for (const { row } of rows)
      for (const [writer, counter] of row.frontier.entries) seen.raise(writer.hex, counter);
    const ranges = seen.past(named);
    return ranges.length === 0
      ? []
      : await this.tail.take(ranges, this.entered, this.shown, async (missing) =>
          logDots(this.db, this.ref, missing),
        );
  }

  /** {@link Moved} */
  async #moved(before: View, after: View): Promise<{ moved: Logged[]; since: bigint | undefined }> {
    const excluded = this.state
      .past(after)
      .flatMap(([writer, low, high]) =>
        before.knows(writer, low + 1)
          ? [[writer, low, Math.min(high, before.get(writer))] as const]
          : [],
      );
    const moved = await this.#dots(excluded, this.#paged);
    const lagging = new Set(moved.map(({ row }) => row.writer.hex));
    const since =
      excluded.length === 0
        ? undefined
        : excluded.every(([writer]) => lagging.has(writer))
          ? moved.reduce((least, { ts }) => (ts < least ? ts : least), OWN)
          : 0n;
    return { moved, since };
  }

  async #dots(
    ranges: readonly (readonly [string, number, number])[],
    earliest = false,
  ): Promise<Logged[]> {
    const dots = earliest ? "\u0003" : "\u0002";
    const read = ranges.filter((range) => !this.#read.has(dots, range.join()));
    const fresh = await (earliest ? logEarliest : logDots)(
      this.db,
      this.ref,
      read.filter((range) => this.tail.carried(dots, range.join()) === undefined),
    );
    for (const range of read) {
      const carried = this.tail.carried(dots, range.join());
      const rows =
        carried?.map(({ row, ts, seq }) => ({
          row: Row.decode(new Uint8Array(row)),
          ts,
          seq,
          refused: false,
        })) ??
        fresh.filter(
          ({ row }) =>
            row.writer.hex === range[0] && row.counter > range[1] && row.counter <= range[2],
        );
      if (carried === undefined)
        this.tail.carry(
          dots,
          range.join(),
          rows.map(({ row, ts, seq }) => ({ row: arrayBuffer(row.encode()), ts, seq })),
        );
      this.#read.set(dots, range.join(), rows);
    }
    return ranges
      .flatMap((range) => this.#read.get(dots, range.join()) ?? [])
      .sort((a, b) => pastOrder(a, b));
  }

  /** {@link RootLaw}, {@link Shown}, {@link Born}, {@link Released} */
  async fold(
    db: MutationCtx["db"],
    slice: readonly Logged[],
    seeds: boolean,
  ): Promise<{ cuts: Cut[]; shows: boolean }> {
    const { root, rendered } = this;
    if (root === null || rendered === null)
      throw new EmbeddedInvariantError("a fold of a field with no root");
    if (this.moving) throw new EmbeddedInvariantError("a fold of a field whose ids are moving");
    await this.#reach(db, slice);
    const first = slice[0];
    const renders = first !== undefined && !(await this.knows(first));
    if (renders && this.#shown.kind === "unread") {
      await Field.#shows(this.db, this.ref, { root, rendered }, this.#shown.snapshot, this.tail);
      this.#shown = { kind: "read" };
      this.#known = undefined;
    }
    const before = this.shown;
    if (!renders) for (const { row } of slice) before.raise(row.writer.hex, row.counter);
    const keep = this.state;
    const clocks = View.decode(root.clocks);
    const { reclaim } = root;
    const pinned = reclaim?.kind === "pinned" ? View.decode(reclaim.deleted) : undefined;
    const pinners = new Set(reclaim?.kind === "pinned" ? reclaim.pinners : []);
    const deleted = reclaim?.kind === "paused" ? View.decode(reclaim.deleted) : undefined;
    const deployment = Writer.deployment().hex;
    const folded = new Map(root.folded?.map(({ writer, counter }) => [writer, counter]));
    for (const { row, refused } of slice) {
      const writer = row.writer.hex;
      if (row.counter > keep.get(writer))
        if (!refused) folded.delete(writer);
        else if (!folded.has(writer)) folded.set(writer, keep.get(writer));
      keep.raise(writer, row.counter);
      if (deleted !== undefined && row.ops.some(({ form }) => form.kind === "delete"))
        deleted.raise(row.writer.hex, row.counter);
      if (pinned !== undefined && row.writer.hex !== deployment) {
        if (pinned.past(View.authored(row)).length === 0) pinners.delete(row.writer.hex);
        else pinners.add(row.writer.hex);
      }
      for (const op of row.ops)
        if (op.form.kind === "insert" && op.form.first.writer.bytes[0] === REPLICA)
          clocks.raise(
            op.form.first.writer.hex,
            op.form.first.clock + Array.from(op.form.text).length - 1,
          );
        else if (row.writer.hex === deployment) {
          const run = opRun(op);
          if (run?.[1].writer.hex === deployment) clocks.raise(deployment, run[1].clock);
        }
    }
    const after = before.union(keep);
    const tail = renders
      ? await this.tail.take(before.past(keep), true, before, async (missing) =>
          logDots(this.db, this.ref, missing),
        )
      : [];
    const rows = [...slice, ...tail];
    const ids = this.#ids();
    const cuts: Cut[] = [];
    const writes: Write[] = [];
    const containers = new Map<string, Container>(root.containers.map((held) => [held.slot, held]));
    const counts = new Map(root.counts.map(({ slot, sum }) => [slot, sum]));
    const differing: Write[] = [];
    const garbage: string[] = [];
    let seeded = this.seeded;
    const routes = this.#routes(rows, []);
    for (const { route, units } of routes.values()) {
      const slot = pathSlot(route.path);
      const path = pathSteps(route.path);
      switch (route.kind) {
        case "text": {
          const placing = await Placer.open(ids, this.#tree(slot), units);
          Field.#placed(placing);
          if (renders) cuts.push(...placing.cuts(path, route.rich, before, after));
          containers.set(
            slot,
            await placing.persist(db, this.ref, slot, keep.knows, this.floor.knows, garbage),
          );
          break;
        }
        case "count": {
          if (renders)
            cuts.push({
              kind: "value",
              path,
              value: Number(this.#sum(route.path, units, [], after)),
            });
          counts.set(slot, String(this.#sum(route.path, units, [], keep)));
          break;
        }
        case "list": {
          const settled = await settleList(db, this.ref, route.path, route.at, rows, slice, seeds);
          if (renders)
            cuts.push({
              kind: "value",
              path,
              value: listValue(settled.fold, after.frontier, route.at),
            });
          if (settled.floor !== undefined) seeded = seeded.union(settled.floor);
          break;
        }
        default:
          for (const { op, row, index } of units) {
            const write = registerWrite(route, op, row, index);
            if (write === undefined) continue;
            writes.push(write);
            differing.push(write);
          }
      }
    }
    if (renders) {
      const newest = new Newest(writes, after.knows);
      const [registers, omitted, presence] = await Promise.all([
        this.#plain(Field.#plainly(differing), rows).then(
          async (plain) => await new Registers(this.db, this.ref, this.past).cuts(plain, newest),
        ),
        this.#omitted(routes.values(), differing, newest),
        this.#presence(differing, newest),
      ]);
      cuts.push(...registers, ...omitted, ...presence);
    }
    await storeWrites(
      db,
      this.ref,
      writes.filter(
        ({ writer, counter }) => keep.knows(writer, counter) && !this.state.knows(writer, counter),
      ),
    );
    await Promise.all(garbage.flatMap((id) => Field.#gone(db, id)));
    const last = slice.at(-1);
    this.#folded = [...containers.values()];
    const upTo = last === undefined ? root.upTo : { ts: logStamped(db, last.ts), seq: last.seq };
    const at = typeof root.at === "bigint" ? root.at : undefined;
    let digest: string | undefined;
    for (const logged of slice) digest = logNamed(logged, at) ?? digest;
    await db.patch("fieldRoots", root._id, {
      upTo,
      state: keep.bytes,
      folded:
        folded.size === 0
          ? undefined
          : [...folded]
              .sort(([a], [b]) => compare(a, b))
              .map(([writer, counter]) => ({ writer, counter })),
      clocks: clocks.bytes,
      counts: [...counts].map(([slot, sum]) => ({ slot, sum })),
      containers: this.#folded,
      ...(seeded.same(this.seeded) ? {} : { seeded: seeded.bytes }),
      ...(writes.some(({ slot }) => slot === PRESENCE_SLOT) ? { removed: true } : {}),
      ...(digest === undefined ? {} : { digest }),
      ...(ids.split.length === 0 ? {} : { moving: [...ids.split] }),
      ...(reclaim?.kind === "pinned" ? { reclaim: { ...reclaim, pinners: [...pinners] } } : {}),
      ...(reclaim?.kind === "paused" && deleted !== undefined
        ? { reclaim: { ...reclaim, deleted: deleted.bytes } }
        : {}),
    });
    const shows = !after.same(before);
    if (shows) await db.patch("fieldRendered", rendered._id, { shown: after.bytes });
    return { cuts, shows };
  }

  static #gone(this: void, db: MutationCtx["db"], id: string): Promise<void>[] {
    const page = db.normalizeId("fieldPages", id);
    if (page !== null) return [db.delete("fieldPages", page)];
    const node = db.normalizeId("fieldNodes", id);
    return node === null ? [] : [db.delete("fieldNodes", node)];
  }

  /** {@link Hold} */
  async rows(view: View): Promise<Logged[]> {
    return await this.tail.take(view.past(this.state), this.entered, this.shown, async (missing) =>
      logDots(this.db, this.ref, missing),
    );
  }

  /** {@link Located}, {@link Unplaced} */
  async seek(slot: string, units: readonly Unit[], view: View): Promise<Ranks> {
    const { since } = await this.#moved(this.shown, view);
    return await Ranks.open(this, this.#tree(slot), units, view, since, this.#absorbed(slot, view));
  }

  /** {@link Unplaced} */
  async place(
    tree: Tree,
    units: readonly Unit[],
    since: bigint | undefined,
    absorbed: Absorbed | undefined,
  ): Promise<Placer> {
    const placing = await Placer.open(this.#ids(this.tail.keys), tree, units, since, absorbed);
    Field.#placed(placing);
    return placing;
  }

  /** {@link Settled} */
  async key(id: Id): Promise<string | undefined> {
    return await this.#ids(this.tail.keys).key(id);
  }

  /** {@link Unplaced} {@link Settled} */
  async whole(slot: string, units: readonly Unit[], view: View): Promise<Placer> {
    const placing = await Placer.whole(
      this.#ids(this.tail.keys),
      this.#tree(slot),
      units,
      this.#absorbed(slot, view),
    );
    Field.#placed(placing);
    return placing;
  }
}
