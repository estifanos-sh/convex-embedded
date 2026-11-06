import { ConvexError, type Value } from "convex/values";

import { Domain } from "../../lib/domain";
import { hashValue } from "../../lib/hash";
import { EmbeddedInvariantError } from "../../lib/error";
import { LIMITS } from "../../lib/limits";
import { Ops, Row } from "../../sequence/fold/row";
import { Writer } from "../../sequence/id";
import type { Kind } from "../../sequence/schema";
import type { MutationCtx } from "../server";
import { Bytes } from "./bytes";
import { Compile } from "./compile";
import { type Cut, Cuts } from "./cut";
import { Field, type Owner } from "./field";
import { Scalars } from "./fragment";
import { Log } from "./log";
import { Render } from "./render";
import { Tail } from "./tail";
import { View } from "./view";
import type {
  Bounded,
  Cursor,
  Adopted,
  Dead,
  Fence,
  Hosted,
  Refused,
  Root,
  Seeded,
  Snapshot,
  Stamped,
  Stated,
  Unplaced,
} from "../../../../../docs/spec/fields/log.yaml";

/** {@link Cursor} */
const HOSTED_SEQ = Number.MIN_SAFE_INTEGER;

const limited = (message: string) =>
  new ConvexError({ code: "EMBEDDED_INADMISSIBLE", refusal: "limitExceeded", message });

const refused = (message: string) =>
  new ConvexError({ code: "EMBEDDED_INVALID_ARGUMENT", message });

export interface Named {
  readonly field: string;
  readonly kind: Kind;
  readonly started: boolean;
  readonly owner: Owner;
}

/** {@link Stamped} */
export const stamp = (snapshot: bigint): number => Number(snapshot / 1000n);

export class Writing {
  constructor(
    private readonly db: MutationCtx["db"],
    private readonly now: number,
  ) {}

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

  async #started({ field, started, owner }: Named): Promise<void> {
    if (!started) await Field.start(this.db, field, owner);
  }

  /** {@link Fence} */
  async defer(named: Named, row: Row, seq: number, tail: Tail): Promise<void> {
    await this.#started(named);
    await Log.append(this.db, named.field, row, seq);
    tail.logged(row, seq);
  }

  /** {@link Refused} */
  async refuse(
    named: Named,
    row: Row,
    seq: number,
    disclosed: boolean,
    tail: Tail,
  ): Promise<boolean> {
    const { root } = await Field.open(this.db, named.field, named.kind);
    if (root === null || !disclosed) return false;
    const empty = new Row(row.writer, row.counter, row.stamp, row.frontier, []);
    await Log.append(this.db, named.field, empty, seq, true);
    tail.logged(empty, seq, true);
    return true;
  }

  /** {@link Root}, {@link Snapshot} */
  async render(named: Named, row: Row, seq: number, tail: Tail): Promise<void> {
    await this.#started(named);
    const rendered = await this.#rendered(named.field);
    if (rendered === null)
      throw new EmbeddedInvariantError("a push rendering a field with no rendered tail");
    const shown = View.decode(rendered.shown);
    if (shown.get(row.writer.hex) === 0)
      await this.db
        .query("fieldRoots")
        .withIndex("by_field", (q) => q.eq("field", named.field))
        .unique();
    await tail.enter(async (missing) => await Log.dots(this.db, named.field, missing));
    await Log.append(this.db, named.field, row, seq);
    tail.logged(row, seq, false, true);
    shown.raise(row.writer.hex, row.counter);
    await this.db.patch("fieldRendered", rendered._id, { shown: shown.bytes });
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
    const field = await Field.open(this.db, named.field, named.kind, tail);
    if (field.digest === digest) return;
    const writer = Writer.deployment();
    const counter = field.shown.get(writer.hex) + 1;
    const row = await Compile.row(
      field,
      await Render.value(field),
      value,
      [writer, counter],
      this.now,
    );
    if (row.ops.length > 0) {
      const seq = HOSTED_SEQ + counter;
      await Log.append(
        this.db,
        named.field,
        row,
        seq,
        false,
        ts,
        hashValue(Domain.PLAIN, value ?? null),
      );
      await field.raise(this.db, [row]);
      tail.logged(row, seq, false, true);
    }
    await this.shown(named.field, digest);
    tail.rendered(digest);
  }

  /** {@link Adopted} */
  async shown(ref: string, digest: string): Promise<void> {
    const rendered = await this.#rendered(ref);
    if (rendered !== null && rendered.digest !== digest)
      await this.db.patch("fieldRendered", rendered._id, { digest });
  }

  /** {@link Hosted}, {@link Seeded}, {@link Unplaced}, {@link Dead} */
  async head(
    named: Named,
    head: Value | undefined,
    written: Value | undefined,
    dot: readonly [Writer, number],
    seq: number,
    tail: Tail,
    stated?: View,
  ): Promise<{ row: Row; cuts: Cut[] }> {
    if (head !== undefined && (await Field.open(this.db, named.field, named.kind)).root === null)
      await this.adopt(named, head, hashValue(Domain.PLAIN, head), tail);
    await this.#started(named);
    const field = await Field.open(this.db, named.field, named.kind, tail);
    const stood =
      stated !== undefined && field.floor.past(stated).length === 0 ? stated : undefined;
    const placed = stood === undefined ? undefined : await field.through(stood);
    const read = placed === undefined ? undefined : stood;
    const based = placed === undefined ? head : Cuts.apply(head, placed);
    const row = await Compile.row(field, based, written, dot, this.now, read);
    const after = field.shown;
    after.raise(row.writer.hex, row.counter);
    const cuts = await field.view(after, row);
    await Log.append(this.db, named.field, row, seq);
    tail.logged(row, seq, false, true);
    await field.raise(this.db, [row]);
    return { row, cuts };
  }

  async #rendered(ref: string) {
    return await this.db
      .query("fieldRendered")
      .withIndex("by_field", (q) => q.eq("field", ref))
      .unique();
  }

  /** {@link Hosted} */
  async hosted(
    named: Named,
    head: Value | undefined,
    written: Value | undefined,
    digest: string,
  ): Promise<void> {
    const field = await Field.open(this.db, named.field, named.kind);
    if (field.root === null) return;
    const writer = Writer.deployment();
    const counter = field.shown.get(writer.hex) + 1;
    const row = await Compile.row(field, head, written, [writer, counter], this.now);
    await this.shown(named.field, digest);
    if (row.ops.length === 0) return;
    await Log.append(this.db, named.field, row, HOSTED_SEQ + counter);
    await field.raise(this.db, [row]);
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
