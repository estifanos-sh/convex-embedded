import { ConvexError, type Value } from "convex/values";

import { hostedError } from "../../lib/error";
import { Domain } from "../../lib/domain";
import { hashValue } from "../../lib/hash";
import { LIMITS } from "../../lib/limits";
import { Row, opMinted, opRun } from "../../sequence/fold/row";
import { Writer } from "../../sequence/writer";
import { type Kind, itemKind, kindAt } from "../../sequence/schema";
import { equalValues } from "../../sequence/values";
import type { Id, MutationCtx, QueryCtx } from "../server";
import { arrayBuffer } from "./bytes";
import { Compile } from "./compile";
import { type Cut, applyCuts, strayCuts } from "./cut";
import { Field, type Owner } from "./field";
import { Lineage, type Named as Pair, type Positions } from "./lineage";
import { appendLog, logDots, logDot, logNamed, stamp } from "./log";
import { Render } from "./render";
import { pathSlot } from "./route";
import type { Shows } from "./shows";
import { Tail, type Tailed } from "./tail";
import { View } from "./view";
import type {
  Beside,
  Adopted,
  Born,
  Bounded,
  Cursor,
  Dead,
  Hold,
  Hosted,
  Prepared,
  Root,
  Seeded,
  Shown,
  Snapshot,
  Stamped,
  Stated,
  Unplaced,
} from "../../../../../docs/spec/fields/log.yaml";
import type { Unhosted } from "../../../../../docs/spec/fields/lineage.yaml";
import { scalars } from "../../sequence/text/delta";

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
export interface Draft {
  readonly head?: Value | undefined;
  readonly digest?: string | undefined;
  readonly written?: Value | undefined;
  readonly heads?: readonly Positions[] | undefined;
  readonly ids?: readonly Positions[] | undefined;
  /** {@link Stated} */
  readonly second?: true | undefined;
}

export interface Berth {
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
  readonly digest: Shows;
  readonly row?: ArrayBuffer;
}

export interface Compiled {
  readonly adopted?: Step;
  readonly written?: Step & { readonly digest: string };
  /** {@link Adopted} */
  readonly standing?: true;
  readonly cuts: Cut[];
  /** {@link Unhosted} */
  readonly named?: Pair[];
  readonly unstarted?: true;
}

export class Author {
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
    const row = Row.decode(new Uint8Array(bytes));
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
      const spent = op.form.kind === "insert" ? scalars(op.form.text) : opMinted(op);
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

  /** {@link Hold} */
  async defer(named: Named, row: Row, seq: number, tail: Tail, room?: ArrayBuffer): Promise<void> {
    await this.#started(named);
    await appendLog(this.db, named.field, named.owner, row, seq, { wake: named.wake, room });
    tail.logged(row, seq);
  }

  /** {@link Prepared}, {@link Root} */
  async refuse(named: Named, row: Row, seq: number, disclosed: boolean, tail: Tail): Promise<void> {
    if (!disclosed) return;
    const live = await this.db
      .query("fieldLive")
      .withIndex("by_field", (q) => q.eq("field", named.field))
      .first();
    if (live === null) return;
    const empty = new Row(row.writer, row.counter, row.stamp, row.frontier, []);
    await appendLog(this.db, named.field, named.owner, empty, seq, {
      verdict: "refused",
      wake: named.wake,
    });
    tail.logged(empty, seq, true);
  }

  /** {@link Root}, {@link Shown}, {@link Snapshot}, {@link Born} */
  async render(
    named: Named,
    row: Row,
    seq: number,
    tail: Tail,
  ): Promise<{ log: Id<"fieldLog">; passed: boolean }> {
    const born = await this.#started(named);
    const shown = tail.shown.get(row.writer.hex);
    if (born) this.born.add(named.field);
    else if (shown === 0)
      await this.db
        .query("fieldRoots")
        .withIndex("by_floored", (q) => q.eq("field", named.field).gt("floored", this.snapshot))
        .first();
    await tail.enter(async (missing) => await logDots(this.db, named.field, missing));
    const log = await appendLog(this.db, named.field, named.owner, row, seq, {
      verdict: "rendered",
      wake: named.wake,
    });
    tail.logged(row, seq, false, true);
    return { log, passed: new View(row.frontier).get(row.writer.hex) > shown };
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
    if ((await logDot(this.db, ref, writer, counter)) !== null)
      throw hostedError("EMBEDDED_INVARIANT", "a deployment dot is logged twice");
  }

  /** {@link Adopted}, {@link Seeded}, {@link Snapshot} */
  async adopt(
    named: Named,
    value: Value | undefined,
    digest: string,
    tail = new Tail(),
    ts?: bigint,
  ): Promise<Cut[]> {
    await this.#started(named);
    const field = await Field.open(this.db, named.field, named.kind, this.snapshot, tail);
    if ((field.digest ?? NOTHING) === digest) return [];
    const writer = Writer.deployment();
    const counter = await this.#counter(field);
    const row = await Compile.row(
      field,
      await Render.value(field),
      value,
      [writer, counter],
      this.now,
    );
    const seq = HOSTED_SEQ + counter;
    if (row.ops.length > 0) tail.logged(row, seq, false, true);
    const strays = await Author.#strays(this.db, named, this.snapshot, tail, value);
    if (row.ops.length > 0)
      await appendLog(this.db, named.field, named.owner, row, seq, {
        verdict: "rendered",
        digest: strays.length > 0 ? { seed: digest } : digest,
        wake: named.wake,
        ...(ts === undefined ? {} : { ts }),
      });
    else if (strays.length === 0) await this.shown(named.field, digest, this.snapshot);
    if (strays.length === 0) tail.rendered(digest);
    return strays;
  }

  /** {@link Adopted} */
  static async #strays(
    this: void,
    db: QueryCtx["db"],
    { field, kind }: Pick<Named, "field" | "kind">,
    snapshot: bigint,
    tail: Tail,
    value: Value | undefined,
    entered = false,
  ): Promise<Cut[]> {
    const adopted = await Field.open(db, field, kind, snapshot, tail, entered);
    return strayCuts(kind, value, await Render.ids(adopted));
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
    { digest: seen = NOTHING, second, ...hosted }: Draft,
    dot: readonly [Writer, number],
    seq: number,
    tail: Tail,
    pushed?: Row,
  ): Promise<{ row: Row; cuts: Cut[]; log: Id<"fieldLog">; passed: boolean }> {
    const opened = await Field.open(this.db, named.field, named.kind, this.snapshot, tail);
    const { head, written } = await Author.#lineaged(
      this.db,
      opened,
      seen === (opened.digest ?? NOTHING) && Lineage.aligned(named.kind),
      hosted,
    );
    let strays: Cut[] = [];
    if (head !== undefined && opened.root === null)
      strays = await this.adopt(named, head, seen, tail);
    if (await this.#started(named)) this.born.add(named.field);
    const [writer, counter] = dot;
    const { hex: deployment } = Writer.deployment();
    const at = typeof opened.root?.at === "bigint" ? opened.root.at : undefined;
    let last = 0;
    for (const logged of await logDots(this.db, named.field, [
      [writer.hex, tail.shown.get(writer.hex), counter - 1],
      [deployment, tail.shown.get(deployment), Number.MAX_SAFE_INTEGER],
    ])) {
      if (logged.row.writer.hex === writer.hex) last = Math.max(last, logged.row.counter);
      tail.read(logged, logged.rendered === true || logged.row.writer.hex === deployment);
      const shows = logNamed(logged, at);
      if (shows !== undefined) tail.rendered(shows);
    }
    const moved = await Field.open(this.db, named.field, named.kind, this.snapshot, tail);
    if (moved.root !== null && seen !== (moved.digest ?? NOTHING))
      strays = await this.adopt(named, head, seen, tail);
    const field = await Field.open(this.db, named.field, named.kind, this.snapshot, tail);
    const passed = last > field.shown.get(writer.hex);
    const read = await field.head(writer.hex, counter, pushed);
    const stood = applyCuts(head, strays);
    const based = read === undefined ? stood : applyCuts(stood, read.cuts);
    const row = await Compile.row(field, based, written, dot, this.now, read?.view);
    if (second === true && pushed !== undefined) Author.#beside(named.kind, row, pushed);
    const after = field.shown;
    after.raise(row.writer.hex, row.counter);
    const cuts = [...strays, ...(await field.view(after, row))];
    const log = await appendLog(this.db, named.field, named.owner, row, seq, {
      verdict: "rendered",
      wake: named.wake,
    });
    tail.logged(row, seq, false, true);
    return { row, cuts, log, passed };
  }

  /** {@link Beside} */
  static #beside(this: void, kind: Kind, row: Row, pushed: Row): void {
    const adds = Author.#adds(kind, pushed);
    for (const [slot, { counts, sum }] of Author.#adds(kind, row)) {
      const own = adds.get(slot)?.sum ?? 0;
      if (counts ? sum !== own : sum > own)
        throw refused("a record writes again what a row the log does not hold will bring");
    }
  }

  /** {@link Beside} */
  static #adds(this: void, kind: Kind, row: Row): Map<string, { counts: boolean; sum: number }> {
    const made = new Set<string>();
    const out = new Map<string, { counts: boolean; sum: number }>();
    for (const op of row.ops) {
      const run = opRun(op);
      const { form, path } = op;
      if (form.kind === "place" && run !== undefined)
        for (let at = 0; at < form.values.length; at++) made.add(run[0].add(at).key);
      if (path.some((step) => "item" in step && made.has(step.item.key))) continue;
      const of = kindAt(kind, path);
      const plain =
        form.kind === "insert" ||
        (form.kind === "place" && of !== undefined && itemKind(of)?.kind === "value");
      if (!plain && form.kind !== "count") continue;
      const slot = pathSlot(path);
      const held = out.get(slot)?.sum ?? 0;
      out.set(slot, {
        counts: form.kind === "count",
        sum: held + (form.kind === "count" ? form.diff : opMinted(op)),
      });
    }
    return out;
  }

  /** {@link Hosted}, {@link Snapshot}, {@link Adopted} */
  static async compile(
    this: void,
    db: QueryCtx["db"],
    snapshot: bigint,
    hosting: Berth,
    tail = new Tail(),
    entered = false,
  ): Promise<Compiled | undefined> {
    const { field: ref, kind, headDigest, digest } = hosting;
    const opened = await Field.open(db, ref, kind, snapshot, tail, entered);
    if (opened.root === null) return { cuts: [], unstarted: true };
    const now = stamp(snapshot);
    const seen = headDigest ?? NOTHING;
    const current = seen === (opened.digest ?? NOTHING);
    const { head, written, named } = await Author.#lineaged(
      db,
      opened,
      current && Lineage.aligned(kind),
      hosting,
    );
    const { step: adopted, strays } = current
      ? { step: undefined, strays: [] }
      : await Author.adoption(opened, head, seen, now, snapshot, entered);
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
      if (
        strays.length > 0 ||
        (!equalValues(head ?? null, written ?? null) &&
          strayCuts(kind, written, await Render.ids(field)).length > 0)
      )
        return { ...stepped, standing: true, cuts: strays };
      if ((field.digest ?? NOTHING) !== digest)
        return { ...stepped, written: { digest }, cuts: [] };
      return adopted === undefined ? undefined : { ...stepped, cuts: [] };
    }
    const after = field.shown;
    after.raise(writer.hex, counter);
    return {
      ...stepped,
      written: { digest, row: arrayBuffer(row.encode()) },
      cuts: [...strays, ...(await field.view(after, row))],
    };
  }

  /** {@link Unhosted} */
  static async #lineaged(
    this: void,
    db: QueryCtx["db"],
    field: Field,
    aligned: boolean,
    { head, heads = [], written, ids = [] }: Pick<Draft, "head" | "heads" | "written" | "ids">,
  ): Promise<{ head: Value | undefined; written: Value | undefined; named: Pair[] }> {
    const held = Lineage.placed(head, heads);
    const placed = Lineage.placed(written, ids);
    if (held.length === 0 && placed.length === 0) return { head, written, named: [] };
    const rendered = aligned && held.length > 0 ? await Render.ids(field) : undefined;
    const known = await new Lineage(db).unhosted(rendered, aligned ? held : [], [
      ...held,
      ...placed,
    ]);
    const lineage = (table: string, id: string) => known.get(table, id) ?? id;
    return {
      head: Lineage.rewrite(head, held, lineage),
      written: Lineage.rewrite(written, placed, lineage),
      named: [...known.entries()].flatMap(([table, id, of]) =>
        of === id ? [] : [{ table, id, lineage: of }],
      ),
    };
  }

  /** {@link Hosted}, {@link Seeded} */
  async start(named: Named, hosting: Berth): Promise<Compiled | undefined> {
    const tail = new Tail();
    const empty = await Field.open(this.db, named.field, named.kind, this.snapshot, tail);
    const { head } = await Author.#lineaged(this.db, empty, false, hosting);
    await this.adopt(named, head, hosting.headDigest ?? NOTHING, tail);
    return await Author.compile(this.db, this.snapshot, hosting, tail, true);
  }

  /** {@link Adopted}, {@link Snapshot} */
  static async adoption(
    this: void,
    field: Field,
    value: Value | undefined,
    digest: string,
    now: number,
    snapshot: bigint,
    entered: boolean,
  ): Promise<{ step: Step; strays: Cut[] }> {
    const writer = Writer.deployment();
    const counter = field.shown.get(writer.hex) + 1;
    const row = await Compile.row(field, await Render.value(field), value, [writer, counter], now);
    if (row.ops.length > 0) field.tail.logged(row, HOSTED_SEQ + counter, false, true);
    const named = { field: field.ref, kind: field.kind };
    const strays = await Author.#strays(field.db, named, snapshot, field.tail, value, entered);
    if (strays.length === 0) field.tail.rendered(digest);
    const step: Step = {
      digest: strays.length > 0 ? { seed: digest } : digest,
      ...(row.ops.length === 0 ? {} : { row: arrayBuffer(row.encode()) }),
    };
    return { step, strays };
  }

  /** {@link Adopted}, {@link Snapshot} */
  async apply(named: Named, step: Step): Promise<void> {
    await this.#started(named);
    await this.adopted(named.field, named.owner, step);
  }

  /** {@link Adopted} */
  async adopted(ref: string, owner: Owner, { digest, row }: Step): Promise<void> {
    if (row !== undefined) await this.hosted(ref, owner, Row.decode(new Uint8Array(row)), digest);
    else if (typeof digest === "string") await this.shown(ref, digest, this.snapshot);
  }

  /** {@link Hosted}, {@link Root} */
  async hosted(ref: string, owner: Owner, row: Row, digest: Shows): Promise<Id<"fieldLog">> {
    await this.#unlogged(ref, row.writer.hex, row.counter);
    await this.db
      .query("fieldLog")
      .withIndex("by_cursor", (q) => q.eq("field", ref).gt("ts", this.snapshot))
      .first();
    return await appendLog(this.db, ref, owner, row, HOSTED_SEQ + row.counter, {
      verdict: "rendered",
      digest,
    });
  }
}
