import { ConvexError, type Value } from "convex/values";

import { hostedError } from "../../lib/error";
import { Domain } from "../../lib/domain";
import { hashValue } from "../../lib/hash";
import { LIMITS } from "../../lib/limits";
import { Ops, Row } from "../../sequence/fold/row";
import { Writer } from "../../sequence/id";
import type { Kind } from "../../sequence/schema";
import type { Id, MutationCtx, QueryCtx } from "../server";
import { Bytes } from "./bytes";
import { Compile } from "./compile";
import { type Cut, Cuts } from "./cut";
import { Field, type Owner } from "./field";
import { Lineage, type Named as Pair, type Positions } from "./lineage";
import { Scalars } from "./fragment";
import { Log } from "./log";
import { Render } from "./render";
import { Tail, type Tailed } from "./tail";
import { View } from "./view";
import type {
  Born,
  Bounded,
  Cursor,
  Adopted,
  Dead,
  Fence,
  Hosted,
  Refused,
  Root,
  Seeded,
  Shown,
  Snapshot,
  Stamped,
  Stated,
  Unplaced,
} from "../../../../../docs/spec/fields/log.yaml";
import type { Unhosted } from "../../../../../docs/spec/fields/lineage.yaml";

/** {@link Cursor} */
const HOSTED_SEQ = Number.MIN_SAFE_INTEGER;

const NOTHING = hashValue(Domain.PLAIN, null);

const limited = (message: string) =>
  new ConvexError({ code: "EMBEDDED_INADMISSIBLE", refusal: "limitExceeded", message });

const refused = (message: string) =>
  new ConvexError({ code: "EMBEDDED_INVALID_ARGUMENT", message });

export interface Named {
  readonly field: string;
  readonly kind: Kind;
  readonly started: boolean;
  readonly owner: Owner;
  readonly wake?: string | undefined;
}

/** {@link Adopted} */
export interface Compiling {
  readonly head?: Value | undefined;
  readonly digest?: string | undefined;
  readonly written?: Value | undefined;
  readonly heads?: readonly Positions[] | undefined;
  readonly ids?: readonly Positions[] | undefined;
}

export interface Hosting {
  readonly field: string;
  readonly kind: Kind;
  readonly head?: Value | undefined;
  readonly headDigest?: string | undefined;
  readonly written?: Value | undefined;
  readonly digest: string;
  readonly heads?: readonly Positions[] | undefined;
  readonly ids?: readonly Positions[] | undefined;
}

/** {@link Hosted} */
export interface Step {
  readonly digest: string;
  readonly row?: ArrayBuffer;
}

export interface Compiled {
  readonly adopted?: Step;
  readonly written?: Step;
  readonly cuts: Cut[];
  /** {@link Unhosted} */
  readonly named?: Pair[];
  readonly unstarted?: true;
}

/** {@link Stamped} */
export const stamp = (snapshot: bigint): number => Number(snapshot / 1000n);

export class Writing {
  private readonly now: number;
  /** {@link Born} */
  readonly born = new Set<string>();

  constructor(
    private readonly db: MutationCtx["db"],
    private readonly snapshot: bigint,
  ) {
    this.now = stamp(snapshot);
  }

  /** {@link Bounded}, {@link Stamped}, {@link Stated} */
  static admit(
    this: void,
    bytes: ArrayBuffer,
    writer: Writer,
    counter: number,
    clock: number,
    minted: number,
    now: number,
  ): Row {
    const row = Row.decode(Bytes.of(bytes));
    if (row.writer.hex !== writer.hex || row.counter !== counter)
      throw refused("a pushed row names another writer or counter than its record");
    if (row.frontier.entries.some(([named, at]) => named.hex === writer.hex && at >= counter))
      throw refused("a pushed row's frontier names its own dot or a later one");
    if (row.ops.length > LIMITS.recordCommands)
      throw limited(`a record holds more than ${LIMITS.recordCommands} commands`);
    for (const op of row.ops) {
      const first =
        op.form.kind === "insert" || op.form.kind === "place" ? op.form.first : undefined;
      if (first === undefined) continue;
      const spent = op.form.kind === "insert" ? Scalars.count(op.form.text) : Ops.minted(op);
      if (
        first.writer.hex !== writer.hex ||
        first.clock < clock ||
        first.clock + spent > clock + minted
      )
        throw refused("a pushed row mints an id outside its record's clocks");
    }
    return new Row(row.writer, row.counter, now, row.frontier, row.ops);
  }

  async #started({ field, started, owner }: Named): Promise<boolean> {
    return !started && (await Field.start(this.db, field, owner));
  }

  /** {@link Shown}, {@link Snapshot} */
  static async handed(
    this: void,
    db: QueryCtx["db"],
    snapshot: bigint,
    tails: readonly { field: string; tail: Tailed }[],
  ): Promise<Map<string, Tail>> {
    return new Map(
      await Promise.all(
        tails.map(async ({ field, tail }) => {
          const decoded = Tail.decode(tail);
          const { opened } = decoded;
          if (opened !== undefined && opened < snapshot)
            await Field.caught(db, field, snapshot, decoded);
          return [field, decoded] as const;
        }),
      ),
    );
  }

  /** {@link Fence} */
  async defer(named: Named, row: Row, seq: number, tail: Tail): Promise<void> {
    await this.#started(named);
    await Log.append(this.db, named.field, row, seq, { wake: named.wake });
    tail.logged(row, seq);
  }

  /** {@link Refused}, {@link Root} */
  async refuse(named: Named, row: Row, seq: number, disclosed: boolean, tail: Tail): Promise<void> {
    if (!disclosed) return;
    const live = await this.db
      .query("fieldLive")
      .withIndex("by_field", (q) => q.eq("field", named.field))
      .first();
    if (live === null) return;
    const empty = new Row(row.writer, row.counter, row.stamp, row.frontier, []);
    await Log.append(this.db, named.field, empty, seq, { refused: true, wake: named.wake });
    tail.logged(empty, seq, true);
  }

  /** {@link Root}, {@link Shown}, {@link Snapshot}, {@link Born} */
  async render(
    named: Named,
    row: Row,
    seq: number,
    tail: Tail,
    digest?: string,
  ): Promise<{ log: Id<"fieldLog">; passed: boolean }> {
    const born = await this.#started(named);
    const shown = tail.shown.get(row.writer.hex);
    if (born) this.born.add(named.field);
    else if (shown === 0)
      await this.db
        .query("fieldRoots")
        .withIndex("by_floored", (q) => q.eq("field", named.field).gt("floored", this.snapshot))
        .first();
    await tail.enter(async (missing) => await Log.dots(this.db, named.field, missing));
    const log = await Log.append(this.db, named.field, row, seq, {
      rendered: true,
      wake: named.wake,
      ...(digest === undefined ? {} : { digest }),
    });
    tail.logged(row, seq, false, true);
    if (digest !== undefined) tail.rendered(digest);
    return { log, passed: View.of(row.frontier).get(row.writer.hex) > shown };
  }

  /** {@link Hosted} */
  async #counter(field: Field): Promise<number> {
    const { hex } = Writer.deployment();
    const counter = field.shown.get(hex) + 1;
    await this.#unlogged(field.ref, hex, counter);
    return counter;
  }

  /** {@link Hosted} */
  async #unlogged(ref: string, writer: string, counter: number): Promise<void> {
    if (await Log.has(this.db, ref, writer, counter))
      throw hostedError("EMBEDDED_INVARIANT", "a deployment dot is logged twice");
  }

  /** {@link Adopted}, {@link Seeded}, {@link Snapshot} */
  async adopt(
    named: Named,
    value: Value | undefined,
    digest: string,
    tail = new Tail(),
    ts?: bigint,
  ): Promise<void> {
    await this.#started(named);
    const field = await Field.open(this.db, named.field, named.kind, this.snapshot, tail);
    if ((field.digest ?? NOTHING) === digest) return;
    const writer = Writer.deployment();
    const counter = await this.#counter(field);
    const row = await Compile.row(
      field,
      await Render.value(field),
      value,
      [writer, counter],
      this.now,
    );
    if (row.ops.length === 0) await this.shown(named.field, digest, this.snapshot);
    else {
      const seq = HOSTED_SEQ + counter;
      await Log.append(this.db, named.field, row, seq, {
        rendered: true,
        digest,
        wake: named.wake,
        ...(ts === undefined ? {} : { ts }),
      });
      tail.logged(row, seq, false, true);
    }
    tail.rendered(digest);
  }

  /** {@link Adopted}, {@link Shown} */
  async shown(ref: string, digest: string, at?: bigint): Promise<void> {
    const root = await this.db
      .query("fieldRoots")
      .withIndex("by_field", (q) => q.eq("field", ref))
      .unique();
    if (root !== null)
      await this.db.patch("fieldRoots", root._id, { digest, at: at ?? this.db.vars.commitTs });
  }

  /** {@link Shown} */
  async unmoved(log: Id<"fieldLog">): Promise<void> {
    const logged = await this.db.get("fieldLog", log);
    if (logged === null) return;
    const rendered = await this.db
      .query("fieldRendered")
      .withIndex("by_field", (q) => q.eq("field", logged.field))
      .unique();
    if (rendered === null) return;
    const shown = View.decode(rendered.shown);
    shown.raise(logged.writer, logged.counter);
    await this.db.patch("fieldRendered", rendered._id, { shown: shown.bytes });
  }

  /** {@link Hosted}, {@link Seeded}, {@link Unplaced}, {@link Dead}, {@link Born} */
  async head(
    named: Named,
    { digest: seen = NOTHING, ...hosted }: Compiling,
    dot: readonly [Writer, number],
    seq: number,
    tail: Tail,
    pushed?: Row,
    digest?: string,
  ): Promise<{ row: Row; cuts: Cut[]; log: Id<"fieldLog">; passed: boolean }> {
    const opened = await Field.open(this.db, named.field, named.kind, this.snapshot, tail);
    const { head, written } = await Writing.#lineaged(
      this.db,
      opened,
      seen === (opened.digest ?? NOTHING) && Lineage.aligned(named.kind),
      hosted,
    );
    if (head !== undefined && opened.root === null) await this.adopt(named, head, seen, tail);
    if (await this.#started(named)) this.born.add(named.field);
    const [writer, counter] = dot;
    const { hex: deployment } = Writer.deployment();
    const at = typeof opened.root?.at === "bigint" ? opened.root.at : undefined;
    let last = 0;
    for (const logged of await Log.dots(this.db, named.field, [
      [writer.hex, tail.shown.get(writer.hex), counter - 1],
      [deployment, tail.shown.get(deployment), Number.MAX_SAFE_INTEGER],
    ])) {
      if (logged.row.writer.hex === writer.hex) last = Math.max(last, logged.row.counter);
      tail.read(logged, logged.rendered === true || logged.row.writer.hex === deployment);
      const shows = Log.named(logged, at);
      if (shows !== undefined) tail.rendered(shows);
    }
    const moved = await Field.open(this.db, named.field, named.kind, this.snapshot, tail);
    if (moved.root !== null && seen !== (moved.digest ?? NOTHING))
      await this.adopt(named, head, seen, tail);
    const field = await Field.open(this.db, named.field, named.kind, this.snapshot, tail);
    const passed = last > field.shown.get(writer.hex);
    const stated = pushed === undefined ? field.shown : View.of(pushed.frontier);
    stated.raise(writer.hex, counter - 1);
    const stood =
      pushed !== undefined && field.below(stated, Log.ranged(pushed)) ? undefined : stated;
    const placed =
      stood === undefined ? undefined : await field.through(stood, undefined, writer.hex);
    const read = placed === undefined ? undefined : stood;
    const based = placed === undefined ? head : Cuts.apply(head, placed);
    const compiled = await Compile.row(field, based, written, dot, this.now, read);
    const row =
      read !== undefined && field.below(read, Log.ranged(compiled))
        ? await Compile.shown(field, head, compiled, this.now)
        : compiled;
    const after = field.shown;
    after.raise(row.writer.hex, row.counter);
    const cuts = await field.view(after, row);
    const log = await Log.append(this.db, named.field, row, seq, {
      rendered: true,
      wake: named.wake,
      ...(digest === undefined ? {} : { digest }),
    });
    tail.logged(row, seq, false, true);
    if (digest !== undefined) tail.rendered(digest);
    return { row, cuts, log, passed };
  }

  /** {@link Hosted}, {@link Snapshot}, {@link Adopted} */
  static async compile(
    this: void,
    db: QueryCtx["db"],
    snapshot: bigint,
    hosting: Hosting,
    tail = new Tail(),
    entered = false,
  ): Promise<Compiled | undefined> {
    const { field: ref, kind, headDigest, digest } = hosting;
    const opened = await Field.open(db, ref, kind, snapshot, tail, entered);
    if (opened.root === null) return { cuts: [], unstarted: true };
    const now = stamp(snapshot);
    const seen = headDigest ?? NOTHING;
    const current = seen === (opened.digest ?? NOTHING);
    const { head, written, named } = await Writing.#lineaged(
      db,
      opened,
      current && Lineage.aligned(kind),
      hosting,
    );
    const adopted = current ? undefined : await Writing.adoption(opened, head, seen, now);
    const field =
      adopted === undefined ? opened : await Field.open(db, ref, kind, snapshot, tail, entered);
    const stepped = {
      ...(adopted === undefined ? {} : { adopted }),
      ...(named.length === 0 ? {} : { named }),
    };
    const writer = Writer.deployment();
    const counter = field.shown.get(writer.hex) + 1;
    const row = await Compile.row(field, head, written, [writer, counter], now);
    if (row.ops.length === 0) {
      if ((field.digest ?? NOTHING) !== digest)
        return { ...stepped, written: { digest }, cuts: [] };
      return adopted === undefined ? undefined : { ...stepped, cuts: [] };
    }
    const after = field.shown;
    after.raise(writer.hex, counter);
    return {
      ...stepped,
      written: { digest, row: Bytes.buffer(row.encode()) },
      cuts: await field.view(after, row),
    };
  }

  /** {@link Unhosted} */
  static async #lineaged(
    this: void,
    db: QueryCtx["db"],
    field: Field,
    aligned: boolean,
    { head, heads = [], written, ids = [] }: Pick<Compiling, "head" | "heads" | "written" | "ids">,
  ): Promise<{ head: Value | undefined; written: Value | undefined; named: Pair[] }> {
    const held = Lineage.placed(head, heads);
    const placed = Lineage.placed(written, ids);
    if (held.length === 0 && placed.length === 0) return { head, written, named: [] };
    const rendered = aligned && held.length > 0 ? await Render.ids(field) : undefined;
    const known = await new Lineage(db).unhosted(rendered, aligned ? held : [], [
      ...held,
      ...placed,
    ]);
    const lineage = (table: string, id: string) => known.get(`${table}\u0000${id}`) ?? id;
    return {
      head: Lineage.rewrite(head, held, lineage),
      written: Lineage.rewrite(written, placed, lineage),
      named: [...known].flatMap(([key, of]) => {
        const [table = "", id = ""] = key.split("\u0000");
        return of === id ? [] : [{ table, id, lineage: of }];
      }),
    };
  }

  /** {@link Hosted}, {@link Seeded} */
  async start(named: Named, hosting: Hosting): Promise<Compiled | undefined> {
    const tail = new Tail();
    const empty = await Field.open(this.db, named.field, named.kind, this.snapshot, tail);
    const { head } = await Writing.#lineaged(this.db, empty, false, hosting);
    await this.adopt(named, head, hosting.headDigest ?? NOTHING, tail);
    return await Writing.compile(this.db, this.snapshot, hosting, tail, true);
  }

  /** {@link Adopted}, {@link Snapshot} */
  static async adoption(
    this: void,
    field: Field,
    value: Value | undefined,
    digest: string,
    now: number,
  ): Promise<Step> {
    const writer = Writer.deployment();
    const counter = field.shown.get(writer.hex) + 1;
    const row = await Compile.row(field, await Render.value(field), value, [writer, counter], now);
    field.tail.rendered(digest);
    if (row.ops.length === 0) return { digest };
    field.tail.logged(row, HOSTED_SEQ + counter, false, true);
    return { digest, row: Bytes.buffer(row.encode()) };
  }

  /** {@link Adopted}, {@link Snapshot} */
  async apply(named: Named, { digest, row }: Step): Promise<void> {
    await this.#started(named);
    if (row === undefined) await this.shown(named.field, digest, this.snapshot);
    else await this.hosted(named.field, Row.decode(Bytes.of(row)), digest);
  }

  /** {@link Hosted}, {@link Root} */
  async hosted(ref: string, row: Row, digest: string): Promise<Id<"fieldLog">> {
    await this.#unlogged(ref, row.writer.hex, row.counter);
    await this.db
      .query("fieldLog")
      .withIndex("by_cursor", (q) => q.eq("field", ref).gt("ts", this.snapshot))
      .first();
    return await Log.append(this.db, ref, row, HOSTED_SEQ + row.counter, {
      rendered: true,
      digest,
    });
  }

  /** {@link Fence} */
  async fence(row: { table: string; rowId: string }): Promise<void> {
    await Writing.#fence(this.db, row);
  }

  /** {@link Fence} */
  async bump({ table, rowId }: { table: string; rowId: string }): Promise<void> {
    const held = await Writing.#fence(this.db, { table, rowId });
    if (held === null) await this.db.insert("fieldFences", { table, rowId, n: 1 });
    else await this.db.patch("fieldFences", held._id, { n: held.n + 1 });
  }

  static async #fence(
    this: void,
    db: MutationCtx["db"],
    { table, rowId }: { table: string; rowId: string },
  ) {
    return await db
      .query("fieldFences")
      .withIndex("by_row", (q) => q.eq("table", table).eq("rowId", rowId))
      .unique();
  }
}
