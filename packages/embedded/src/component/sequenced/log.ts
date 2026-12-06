import { Row } from "../../sequence/fold/row";
import { Writer } from "../../sequence/id";
import type { Doc, Id, MutationCtx, QueryCtx } from "../server";
import { Bytes } from "./bytes";
import { Lineage } from "./lineage";
import type { Showing } from "./showing";
import { View } from "./view";
import type {
  Born,
  Cursor,
  Feed,
  Listed,
  Moved,
  Seeded,
  Settled,
  Shown,
  Slice,
  Spelled,
  Stated,
  Unshown,
} from "../../../../../docs/spec/fields/log.yaml";
import type { Tail } from "../../../../../docs/spec/fields/feeds.yaml";
import type { Frontier } from "../../../../../docs/spec/fields/merge.yaml";
import type { Diverged } from "../../../../../docs/spec/sync/drift.yaml";

/** {@link Slice} */
const SLICE_BYTES = 2_097_152;
const SLICE_OPS = 2048;

/** {@link Feed}, {@link Tail}: what one call's feed reads may still spend, every field's together. */
export interface Allowance {
  readonly bytes: number;
  readonly documents: number;
  readonly ranges: number;
  readonly taken?: true;
}

export interface Logged {
  readonly row: Row;
  readonly ts: bigint;
  readonly seq: number;
  readonly refused: boolean;
  readonly digest?: string | undefined;
  readonly rendered?: boolean | undefined;
}

/** Whether a field shows a logged row ({@link Shown}). */
export type Knows = (logged: Logged) => boolean | Promise<boolean>;

export interface Mark {
  readonly refused?: boolean;
  readonly rendered?: boolean;
  readonly digest?: string;
  readonly ts?: bigint;
  readonly wake?: string | undefined;
  /** The record's room reference, which the fold that renders the row takes a mark of. */
  readonly room?: ArrayBuffer | undefined;
}

/** {@link Cursor} */
export interface Past {
  readonly ts: bigint;
  readonly seq: number;
}

const OWN = 9_223_372_036_854_775_807n;

/** The cursor of a field no fold has passed a row of. */
export const ORIGIN: Past = { ts: 0n, seq: 0 };

/** {@link Cursor} */
export class Log {
  static readonly OWN = OWN;
  /** {@link Cursor}: the place of a row's cursor past every line of its transaction, which a walk
   * past it reads from the next transaction on, one index range. */
  static readonly CLOSED = Number.MAX_SAFE_INTEGER;
  /** What one page of a field's log reads at most, so the tails a walk reads (`server/budget.ts`, `TAILS`) leave its page room. */
  static readonly PAGE: Allowance = {
    bytes: SLICE_BYTES,
    documents: 2048,
    ranges: 512,
  };
  /** {@link Tail}: a field's reads past its rows: `moved`, `fieldLive`, `fieldRendered`, two log ranges, `Showing.get`. */
  static readonly FIELD = { documents: 5, ranges: 7 } as const;

  static decode(this: void, doc: Doc<"fieldLog">): Logged {
    return {
      row: Row.decode(Bytes.of(doc.row)),
      ts: typeof doc.ts === "bigint" ? doc.ts : OWN,
      seq: doc.seq,
      refused: doc.refused === true,
      ...(doc.digest === undefined ? {} : { digest: doc.digest }),
      ...(doc.rendered === true ? { rendered: true } : {}),
    };
  }

  static own(this: void, row: Row, seq: number): Logged {
    return { row, ts: OWN, seq, refused: false };
  }

  static async append(
    this: void,
    db: MutationCtx["db"],
    field: string,
    { table, rowId }: { readonly table: string; readonly rowId: string },
    row: Row,
    seq: number,
    { refused, rendered, digest, ts, wake, room }: Mark = {},
  ): Promise<Id<"fieldLog">> {
    const spelled = await Log.spelled(db, field, row);
    return await db.insert("fieldLog", {
      field,
      table,
      rowId,
      ts: ts ?? db.vars.commitTs,
      seq,
      writer: row.writer.hex,
      counter: row.counter,
      ...spelled,
      ...(refused === true ? { refused } : {}),
      ...(rendered === true ? { rendered } : {}),
      ...(digest === undefined ? {} : { digest }),
      ...(wake === undefined ? {} : { wake }),
      ...(room === undefined ? {} : { room }),
    });
  }

  /** {@link Spelled}: `row` closed over its base and whole, and its named spelling's lead over it,
   * which {@link Log.spelling} ends with the whole row's ops. */
  static async spelled(
    this: void,
    db: QueryCtx["db"],
    field: string,
    row: Row,
  ): Promise<{ row: ArrayBuffer; lead: ArrayBuffer }> {
    const doc = await db
      .query("fieldLog")
      .withIndex("by_dot", (q) =>
        q.eq("field", field).eq("writer", row.writer.hex).lt("counter", row.counter),
      )
      .order("desc")
      .first();
    const base = doc === null ? undefined : Row.decode(Bytes.of(doc.row));
    const closed = Log.closed(row, base);
    return { row: Bytes.buffer(closed.encode()), lead: Bytes.buffer(closed.lead(base)) };
  }

  /** {@link Spelled}: a log document's named spelling, as a feed sends it. */
  static spelling(this: void, doc: Doc<"fieldLog">): ArrayBuffer {
    return Bytes.buffer(Row.spelled(Bytes.of(doc.lead), Bytes.of(doc.row)));
  }

  /** {@link Shown} */
  static async shown(
    this: void,
    db: QueryCtx["db"],
    field: string,
    past: Past | bigint,
    snapshot: bigint,
  ): Promise<Logged[]> {
    const ts = typeof past === "bigint" ? past : past.ts;
    const [same, later] = await Promise.all([
      typeof past === "bigint"
        ? []
        : db
            .query("fieldLog")
            .withIndex("by_rendered", (q) =>
              q.eq("field", field).eq("rendered", true).eq("ts", past.ts).gt("seq", past.seq),
            )
            .collect(),
      db
        .query("fieldLog")
        .withIndex("by_rendered", (q) =>
          q.eq("field", field).eq("rendered", true).gt("ts", ts).lte("ts", snapshot),
        )
        .collect(),
    ]);
    return [...same, ...later].map(Log.decode);
  }

  /** {@link Shown} */
  static named(
    this: void,
    { digest, ts }: { readonly digest?: string | undefined; readonly ts: bigint },
    at: bigint | undefined,
  ): string | undefined {
    return at === undefined || ts > at ? digest : undefined;
  }

  /** {@link Shown}: the digest the last row flagged rendered past `past` names, of those the
   * root's `at` does not stand over. */
  static async digested(
    this: void,
    db: QueryCtx["db"],
    field: string,
    past: Past,
    at: bigint | undefined,
    snapshot: bigint,
  ): Promise<string | undefined> {
    const ranges = [
      db
        .query("fieldLog")
        .withIndex("by_rendered", (q) =>
          q.eq("field", field).eq("rendered", true).gt("ts", past.ts).lte("ts", snapshot),
        )
        .order("desc"),
      db
        .query("fieldLog")
        .withIndex("by_rendered", (q) =>
          q.eq("field", field).eq("rendered", true).eq("ts", past.ts).gt("seq", past.seq),
        )
        .order("desc"),
    ];
    for (const range of ranges)
      for await (const doc of range) {
        const digest = Log.named(
          { digest: doc.digest, ts: typeof doc.ts === "bigint" ? doc.ts : OWN },
          at,
        );
        if (digest !== undefined) return digest;
      }
    return undefined;
  }

  /** {@link Shown}: the counter of `writer`'s last row flagged rendered, by `by_flagged`. */
  static async flagged(
    this: void,
    db: QueryCtx["db"],
    field: string,
    writer: string,
  ): Promise<number> {
    const last = await db
      .query("fieldLog")
      .withIndex("by_flagged", (q) =>
        q.eq("field", field).eq("rendered", true).eq("writer", writer),
      )
      .order("desc")
      .first();
    return last?.counter ?? 0;
  }

  /** {@link Unshown} */
  static async above(
    this: void,
    db: QueryCtx["db"],
    field: string,
    writer: string,
    counter: number,
  ): Promise<void> {
    await db
      .query("fieldLog")
      .withIndex("by_dot", (q) => q.eq("field", field).eq("writer", writer).gt("counter", counter))
      .order("desc")
      .first();
  }

  /** {@link Slice} */
  static async slice(
    this: void,
    db: QueryCtx["db"],
    field: string,
    past: Past,
    snapshot: bigint,
    knows: Knows,
    limit = Number.POSITIVE_INFINITY,
  ): Promise<Logged[]> {
    return await Log.#cut(Log.#past(db, field, past, snapshot), knows, limit);
  }

  static async *#past(
    this: void,
    db: QueryCtx["db"],
    field: string,
    past: Past,
    snapshot: bigint,
  ): AsyncGenerator<Doc<"fieldLog">> {
    yield* db
      .query("fieldLog")
      .withIndex("by_cursor", (q) => q.eq("field", field).eq("ts", past.ts).gt("seq", past.seq));
    yield* db
      .query("fieldLog")
      .withIndex("by_cursor", (q) => q.eq("field", field).gt("ts", past.ts).lte("ts", snapshot));
  }

  /** {@link Slice} */
  static async #cut(
    this: void,
    docs: AsyncIterable<Doc<"fieldLog">> | Iterable<Doc<"fieldLog">>,
    knows: Knows,
    limit = Number.POSITIVE_INFINITY,
  ): Promise<Logged[]> {
    const out: Logged[] = [];
    let bytes = 0;
    let ops = 0;
    let moves = false;
    for await (const doc of docs) {
      const logged = Log.decode(doc);
      bytes += doc.row.byteLength;
      ops += logged.row.ops.length;
      const unshown = !(await knows(logged));
      if (
        out.length > 0 &&
        (bytes > SLICE_BYTES || ops > SLICE_OPS || out.length >= limit || (unshown && !moves))
      )
        return out;
      moves ||= unshown;
      out.push(logged);
    }
    return out;
  }

  /** {@link Born}: every row of a field its transaction started, which no bound at a snapshot reads. */
  static async born(
    this: void,
    db: QueryCtx["db"],
    field: string,
  ): Promise<{ slice: Logged[]; shown: View }> {
    const docs = await db
      .query("fieldLog")
      .withIndex("by_cursor", (q) => q.eq("field", field))
      .collect();
    docs.sort((a, b) => a.seq - b.seq);
    const shown = new View();
    for (const { rendered, writer, counter } of docs)
      if (rendered === true) shown.raise(writer, counter);
    return {
      slice: await Log.#cut(docs, ({ row }) => shown.knows(row.writer.hex, row.counter)),
      shown,
    };
  }

  /** {@link Born}: a row its own transaction logged stands at that transaction's commit. */
  static stamped(this: void, db: MutationCtx["db"], ts: bigint): Doc<"fieldLog">["ts"] {
    return ts === OWN ? db.vars.commitTs : ts;
  }

  /** {@link Settled} */
  static async next(
    this: void,
    db: QueryCtx["db"],
    field: string,
    past: Past,
  ): Promise<Doc<"fieldLog"> | null> {
    return (
      (await db
        .query("fieldLog")
        .withIndex("by_cursor", (q) => q.eq("field", field).eq("ts", past.ts).gt("seq", past.seq))
        .first()) ??
      (await db
        .query("fieldLog")
        .withIndex("by_cursor", (q) => q.eq("field", field).gt("ts", past.ts))
        .first())
    );
  }

  /** {@link Exit}: an application row's oldest log row past `past` over every field, by key, one
   * range past a closed cursor ({@link Cursor}). */
  static async after(
    this: void,
    db: QueryCtx["db"],
    table: string,
    rowId: string,
    past: Past,
  ): Promise<Doc<"fieldLog"> | null> {
    return (
      (past.seq === Log.CLOSED
        ? null
        : await db
            .query("fieldLog")
            .withIndex("by_row", (q) =>
              q.eq("table", table).eq("rowId", rowId).eq("ts", past.ts).gt("seq", past.seq),
            )
            .first()) ??
      (await db
        .query("fieldLog")
        .withIndex("by_row", (q) => q.eq("table", table).eq("rowId", rowId).gt("ts", past.ts))
        .first())
    );
  }

  /** {@link Slice}: an application row's log rows past `past` at or below `snapshot`, every field's
   * in one order by key, one range past a closed cursor ({@link Cursor}). */
  static async *row(
    this: void,
    db: QueryCtx["db"],
    table: string,
    rowId: string,
    past: Past,
    snapshot: bigint,
  ): AsyncGenerator<Doc<"fieldLog">> {
    if (past.seq !== Log.CLOSED)
      yield* db
        .query("fieldLog")
        .withIndex("by_row", (q) =>
          q.eq("table", table).eq("rowId", rowId).eq("ts", past.ts).gt("seq", past.seq),
        );
    yield* db
      .query("fieldLog")
      .withIndex("by_row", (q) =>
        q.eq("table", table).eq("rowId", rowId).gt("ts", past.ts).lte("ts", snapshot),
      );
  }

  /** {@link Slice}: whether a slice that took `taken` rows of `bytes` and `ops` stops before the
   * next. */
  static full(this: void, taken: number, bytes: number, ops: number, limit: number): boolean {
    return taken > 0 && (bytes > SLICE_BYTES || ops > SLICE_OPS || taken >= limit);
  }

  /** {@link Feed}, {@link Unshown}, {@link Diverged} */
  static async feed(
    this: void,
    db: QueryCtx["db"],
    field: string,
    cursor: Past | null,
    upTo: bigint,
    showing: Showing,
    room: Allowance = Log.PAGE,
  ): Promise<{
    rows: { row: ArrayBuffer; refused?: true }[];
    prefix: number;
    past: Past | null;
    more: boolean;
    values: unknown[];
    diverged?: true;
    left: Allowance;
  }> {
    const rows: { row: ArrayBuffer; refused?: true }[] = [];
    const values: unknown[] = [];
    let past = cursor;
    let prefix = 0;
    let holding = true;
    let bytes = 0;
    let docs = 0;
    const named = new Set<string>();
    const over = (ids: number) =>
      docs + showing.ranges + ids * Lineage.DOCS >= room.documents ||
      showing.ranges + ids >= room.ranges;
    const read = async (doc: Doc<"fieldLog">): Promise<boolean> => {
      const spelled = Log.spelling(doc);
      bytes += spelled.byteLength;
      docs += 1;
      const exempt = rows.length === 0 && holding && room.taken !== true;
      if (!exempt && (bytes > room.bytes || over(named.size))) return false;
      if (!(await showing.knows(doc))) {
        holding = false;
        return true;
      }
      const carried: unknown[] = [];
      for (const { form } of Row.decode(Bytes.of(doc.row)).ops)
        if ("value" in form) carried.push(form.value);
        else if ("values" in form) carried.push(...form.values);
      const ids = new Set([...named, ...Lineage.minting(carried).keys()]);
      if (!exempt && over(ids.size)) return false;
      for (const id of ids) named.add(id);
      if (holding) {
        past = { ts: typeof doc.ts === "bigint" ? doc.ts : OWN, seq: doc.seq };
        prefix = rows.length + 1;
      }
      rows.push({ row: spelled, ...(doc.refused === true ? { refused: true as const } : {}) });
      values.push(...carried);
      return true;
    };
    const fed = (more: boolean, diverged?: true) => ({
      rows,
      prefix,
      past,
      more,
      values,
      ...(diverged === undefined ? {} : { diverged }),
      left: {
        bytes: room.bytes - bytes,
        documents:
          room.documents - Log.FIELD.documents - docs - showing.ranges - named.size * Lineage.DOCS,
        ranges: room.ranges - Log.FIELD.ranges - showing.ranges - named.size,
        ...(room.taken === true || rows.length > 0 ? { taken: true as const } : {}),
      },
    });
    if (cursor !== null && (await Log.moved(db, field, cursor))) return fed(false, true);
    const after = cursor ?? { ts: 0n, seq: 0 };
    if (after.ts <= upTo)
      for await (const doc of db
        .query("fieldLog")
        .withIndex("by_cursor", (q) =>
          q.eq("field", field).eq("ts", after.ts).gt("seq", after.seq),
        ))
        if (!(await read(doc))) return fed(holding);
    for await (const doc of db
      .query("fieldLog")
      .withIndex("by_cursor", (q) => q.eq("field", field).gt("ts", after.ts).lte("ts", upTo)))
      if (!(await read(doc))) return fed(holding);
    return fed(false);
  }

  /** {@link Tail}: a feed page's allowance within `room`, its first row exempt only where `room` holds a whole page. */
  static within(
    this: void,
    room: { readonly bytes: number; readonly documents: number; readonly ranges: number },
  ): Allowance {
    const whole =
      room.bytes >= Log.PAGE.bytes &&
      room.documents >= Log.PAGE.documents &&
      room.ranges >= Log.PAGE.ranges;
    return {
      bytes: Math.min(Log.PAGE.bytes, room.bytes),
      documents: Math.min(Log.PAGE.documents, room.documents),
      ranges: Math.min(Log.PAGE.ranges, room.ranges),
      ...(whole ? {} : { taken: true as const }),
    };
  }

  /** {@link Tail}: whether `left` holds another field's read. */
  static affords(this: void, left: Allowance): boolean {
    return (
      left.documents > Log.FIELD.documents &&
      left.ranges > Log.FIELD.ranges &&
      (left.taken !== true || left.bytes > 0)
    );
  }

  /** {@link Diverged} */
  static async moved(this: void, db: QueryCtx["db"], field: string, at: Past): Promise<boolean> {
    const row = await db
      .query("fieldLog")
      .withIndex("by_cursor", (q) => q.eq("field", field).eq("ts", at.ts).eq("seq", at.seq))
      .first();
    if (row !== null) return false;
    const rendered = await db
      .query("fieldRendered")
      .withIndex("by_field", (q) => q.eq("field", field))
      .first();
    return rendered !== null;
  }

  /** {@link Seeded}: the digest of the value the deployment's first row took the empty value to,
   * none where the field's log holds no deployment row at counter 1. */
  static async first(this: void, db: QueryCtx["db"], field: string): Promise<string | undefined> {
    const first = await db
      .query("fieldLog")
      .withIndex("by_dot", (q) =>
        q.eq("field", field).eq("writer", Writer.deployment().hex).eq("counter", 1),
      )
      .first();
    return first?.digest;
  }

  /** {@link Seeded} */
  static async seed(
    this: void,
    db: QueryCtx["db"],
    field: string,
    digest: string,
  ): Promise<bigint | undefined> {
    const first = await db
      .query("fieldLog")
      .withIndex("by_cursor", (q) => q.eq("field", field))
      .first();
    return first !== null &&
      first.digest === digest &&
      first.writer === Writer.deployment().hex &&
      typeof first.ts === "bigint"
      ? first.ts
      : undefined;
  }

  /** {@link Stated} */
  static async has(
    this: void,
    db: QueryCtx["db"],
    field: string,
    writer: string,
    counter: number,
  ): Promise<boolean> {
    const held = await db
      .query("fieldLog")
      .withIndex("by_dot", (q) => q.eq("field", field).eq("writer", writer).eq("counter", counter))
      .first();
    return held !== null;
  }

  /** {@link Frontier} */
  static async prior(
    this: void,
    db: QueryCtx["db"],
    field: string,
    row: Row,
    own: readonly Row[] = [],
    from = row.counter,
  ): Promise<Row | undefined> {
    let batched: Row | undefined;
    for (const held of own)
      if (
        held.writer.hex === row.writer.hex &&
        held.counter < row.counter &&
        held.counter > (batched?.counter ?? 0)
      )
        batched = held;
    const unheld = Math.min(from, row.counter);
    if ((batched?.counter ?? 0) + 1 >= unheld) return batched;
    const doc = await db
      .query("fieldLog")
      .withIndex("by_dot", (q) =>
        q
          .eq("field", field)
          .eq("writer", row.writer.hex)
          .gt("counter", batched?.counter ?? 0)
          .lt("counter", unheld),
      )
      .order("desc")
      .first();
    return doc === null ? batched : Row.decode(Bytes.of(doc.row));
  }

  /** {@link Listed} */
  static ranged(this: void, row: Row): boolean {
    return row.ops.some(({ path, form }) =>
      (form.kind === "delete" || form.kind === "mark") && path.some((step) => "item" in step)
        ? form.first.writer.hex !== form.last.writer.hex || form.first.clock !== form.last.clock
        : false,
    );
  }

  /** {@link Frontier} */
  static closed(this: void, row: Row, prior: Row | undefined): Row {
    if (prior === undefined) return row;
    const stated = View.of(row.frontier);
    const joined = stated.union(View.of(prior.frontier));
    joined.raise(prior.writer.hex, prior.counter);
    return joined.same(stated)
      ? row
      : new Row(row.writer, row.counter, row.stamp, joined.frontier, row.ops);
  }

  static past(this: void, { ts, seq }: { ts: Doc<"fieldLog">["ts"]; seq: number }): Past {
    return { ts: typeof ts === "bigint" ? ts : OWN, seq };
  }

  static async #docs(
    this: void,
    db: QueryCtx["db"],
    field: string,
    ranges: readonly (readonly [string, number, number])[],
  ): Promise<Doc<"fieldLog">[]> {
    const docs = await Promise.all(
      ranges.map(([writer, low, high]) =>
        db
          .query("fieldLog")
          .withIndex("by_dot", (q) =>
            q.eq("field", field).eq("writer", writer).gt("counter", low).lte("counter", high),
          )
          .collect(),
      ),
    );
    return docs.flat();
  }

  static async dots(
    this: void,
    db: QueryCtx["db"],
    field: string,
    ranges: readonly (readonly [string, number, number])[],
  ): Promise<Logged[]> {
    return (await Log.#docs(db, field, ranges)).map(Log.decode).sort((a, b) => Log.order(a, b));
  }

  /** {@link Moved} */
  static async earliest(
    this: void,
    db: QueryCtx["db"],
    field: string,
    ranges: readonly (readonly [string, number, number])[],
  ): Promise<Logged[]> {
    const docs = await Promise.all(
      ranges.map(([writer, low, high]) =>
        db
          .query("fieldLog")
          .withIndex("by_dot", (q) =>
            q.eq("field", field).eq("writer", writer).gt("counter", low).lte("counter", high),
          )
          .first(),
      ),
    );
    return docs.flatMap((doc) => (doc === null ? [] : [Log.decode(doc)]));
  }

  static order(this: void, a: Past, b: Past): number {
    if (a.ts !== b.ts) return a.ts < b.ts ? -1 : 1;
    return a.seq - b.seq;
  }
}
