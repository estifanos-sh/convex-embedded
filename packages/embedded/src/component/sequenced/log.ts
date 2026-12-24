import { Row } from "../../sequence/fold/row";
import { Writer } from "../../sequence/writer";
import type { Doc, Id, MutationCtx, QueryCtx } from "../server";
import { arrayBuffer } from "./bytes";
import { Lineage } from "./lineage";
import type { Display } from "./display";
import type { Shows } from "./shows";
import { View } from "./view";
import type {
  Born,
  Control,
  Cursor,
  Feed,
  Listed,
  Moved,
  Seeded,
  Shown,
  Slice,
  Spelled,
  Stamped,
  Stated,
} from "../../../../../docs/spec/fields/log.yaml";
import type { Tail } from "../../../../../docs/spec/fields/feeds.yaml";
import type { Frontier } from "../../../../../docs/spec/fields/merge.yaml";
import type { Diverged } from "../../../../../docs/spec/sync/drift.yaml";

/** {@link Slice} */
const SLICE_BYTES = 2_097_152;
const SLICE_OPS = 2048;

/** {@link Feed} {@link Tail} */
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
  readonly digest?: Shows | undefined;
  readonly rendered?: boolean | undefined;
}

/** {@link Shown} */
export type Knows = (logged: Logged) => boolean | Promise<boolean>;

/** {@link Seeded} */
const logSeeded = (digest: Shows | undefined): string | undefined =>
  typeof digest === "object" ? digest.seed : digest;

export interface Mark {
  readonly verdict?: "rendered" | "refused";
  readonly digest?: Shows;
  readonly ts?: bigint;
  readonly wake?: string | undefined;
  /** {@link Ranked} */
  readonly room?: ArrayBuffer | undefined;
}

/** {@link Cursor} */
export interface Past {
  readonly ts: bigint;
  readonly seq: number;
}

export const OWN = 9_223_372_036_854_775_807n;

export const ORIGIN: Past = { ts: 0n, seq: 0 };

/** {@link Stamped} */
export const stamp = (ts: bigint): number => Number(ts / 1000n);

/** {@link Cursor} */
export const CLOSED = Number.MAX_SAFE_INTEGER;
/** {@link Tail} */
export const LOG_PAGE: Allowance = {
  bytes: SLICE_BYTES,
  documents: 2048,
  ranges: 512,
};
/** {@link Tail} */
export const LOG_FIELD = { documents: 5, ranges: 7 } as const;

export function decodeLogged(doc: Doc<"fieldLog">): Logged {
  return {
    row: Row.decode(new Uint8Array(doc.row)),
    ts: typeof doc.ts === "bigint" ? doc.ts : OWN,
    seq: doc.seq,
    refused: doc.verdict === "refused",
    ...(doc.digest === undefined ? {} : { digest: doc.digest }),
    ...(doc.verdict === "rendered" ? { rendered: true } : {}),
  };
}

export function ownLogged(row: Row, seq: number): Logged {
  return { row, ts: OWN, seq, refused: false };
}

export async function appendLog(
  db: MutationCtx["db"],
  field: string,
  { table, rowId }: { readonly table: string; readonly rowId: string },
  row: Row,
  seq: number,
  { verdict, digest, ts, wake, room }: Mark = {},
): Promise<Id<"fieldLog">> {
  const spelled = await spelledRow(db, field, row);
  return await db.insert("fieldLog", {
    field,
    table,
    rowId,
    ts: ts ?? db.vars.commitTs,
    seq,
    writer: row.writer.hex,
    counter: row.counter,
    ...spelled,
    ...(verdict === undefined ? {} : { verdict }),
    ...(digest === undefined ? {} : { digest }),
    ...(wake === undefined ? {} : { wake }),
    ...(room === undefined ? {} : { room }),
  });
}

/** {@link Spelled} */
export async function spelledRow(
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
  const base = doc === null ? undefined : Row.decode(new Uint8Array(doc.row));
  const closed = closedRow(row, base);
  return { row: arrayBuffer(closed.encode()), lead: arrayBuffer(closed.lead(base)) };
}

/** {@link Spelled} */
export function logSpelling(doc: Doc<"fieldLog">): ArrayBuffer {
  return arrayBuffer(Row.spelled(new Uint8Array(doc.lead), new Uint8Array(doc.row)));
}

/** {@link Shown} */
export async function shownLog(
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
            q.eq("field", field).eq("verdict", "rendered").eq("ts", past.ts).gt("seq", past.seq),
          )
          .collect(),
    db
      .query("fieldLog")
      .withIndex("by_rendered", (q) =>
        q.eq("field", field).eq("verdict", "rendered").gt("ts", ts).lte("ts", snapshot),
      )
      .collect(),
  ]);
  return [...same, ...later].map(decodeLogged);
}

/** {@link Shown} */
export function logNamed(
  { digest, ts }: { readonly digest?: Shows | undefined; readonly ts: bigint },
  at: bigint | undefined,
): string | undefined {
  return typeof digest === "string" && (at === undefined || ts > at) ? digest : undefined;
}

/** {@link Shown} */
export async function logDigested(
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
        q.eq("field", field).eq("verdict", "rendered").gt("ts", past.ts).lte("ts", snapshot),
      )
      .order("desc"),
    db
      .query("fieldLog")
      .withIndex("by_rendered", (q) =>
        q.eq("field", field).eq("verdict", "rendered").eq("ts", past.ts).gt("seq", past.seq),
      )
      .order("desc"),
  ];
  for (const range of ranges)
    for await (const doc of range) {
      const digest = logNamed(
        { digest: doc.digest, ts: typeof doc.ts === "bigint" ? doc.ts : OWN },
        at,
      );
      if (digest !== undefined) return digest;
    }
  return undefined;
}

/** {@link Shown} */
export async function logFlagged(
  db: QueryCtx["db"],
  field: string,
  writer: string,
): Promise<number> {
  const last = await db
    .query("fieldLog")
    .withIndex("by_flagged", (q) =>
      q.eq("field", field).eq("verdict", "rendered").eq("writer", writer),
    )
    .order("desc")
    .first();
  return last?.counter ?? 0;
}

/** {@link Feed} */
export async function logAbove(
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
async function cutDocs(
  docs: AsyncIterable<Doc<"fieldLog">> | Iterable<Doc<"fieldLog">>,
  knows: Knows,
  limit = Number.POSITIVE_INFINITY,
): Promise<Logged[]> {
  const out: Logged[] = [];
  let bytes = 0;
  let ops = 0;
  let moves = false;
  for await (const doc of docs) {
    const logged = decodeLogged(doc);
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

/** {@link Born} */
export async function logBorn(
  db: QueryCtx["db"],
  field: string,
): Promise<{ slice: Logged[]; shown: View }> {
  const docs = await db
    .query("fieldLog")
    .withIndex("by_cursor", (q) => q.eq("field", field))
    .collect();
  docs.sort((a, b) => a.seq - b.seq);
  const shown = new View();
  for (const { verdict, writer, counter } of docs)
    if (verdict === "rendered") shown.raise(writer, counter);
  return {
    slice: await cutDocs(docs, ({ row }) => shown.knows(row.writer.hex, row.counter)),
    shown,
  };
}

/** {@link Born} */
export function logStamped(db: MutationCtx["db"], ts: bigint): Doc<"fieldLog">["ts"] {
  return ts === OWN ? db.vars.commitTs : ts;
}

/** {@link Control} */
export async function logAfter(
  db: QueryCtx["db"],
  table: string,
  rowId: string,
  past: Past,
): Promise<Doc<"fieldLog"> | null> {
  return (
    (past.seq === CLOSED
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

/** {@link Slice} */
export async function* rowLog(
  db: QueryCtx["db"],
  table: string,
  rowId: string,
  past: Past,
  snapshot: bigint,
): AsyncGenerator<Doc<"fieldLog">> {
  if (past.seq !== CLOSED)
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

/** {@link Slice} */
export function logFull(taken: number, bytes: number, ops: number, limit: number): boolean {
  return taken > 0 && (bytes > SLICE_BYTES || ops > SLICE_OPS || taken >= limit);
}

/** {@link Feed}, {@link Diverged} */
export async function logFeed(
  db: QueryCtx["db"],
  field: string,
  cursor: Past | null,
  upTo: bigint,
  showing: Display,
  room: Allowance = LOG_PAGE,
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
    const spelled = logSpelling(doc);
    bytes += spelled.byteLength;
    docs += 1;
    // docs/spec/runtime/limits/fields.yaml, Feed
    const exempt = rows.length === 0 && holding && room.taken !== true;
    if (!exempt && (bytes > room.bytes || over(named.size))) return false;
    if (!(await showing.knows(doc))) {
      holding = false;
      return true;
    }
    const carried: unknown[] = [];
    for (const { form } of Row.decode(new Uint8Array(doc.row)).ops)
      if ("value" in form) carried.push(form.value);
      else if ("values" in form) carried.push(...form.values);
    const ids = new Set([...named, ...Lineage.minting(carried).keys()]);
    if (!exempt && over(ids.size)) return false;
    for (const id of ids) named.add(id);
    if (holding) {
      past = { ts: typeof doc.ts === "bigint" ? doc.ts : OWN, seq: doc.seq };
      prefix = rows.length + 1;
    }
    rows.push({ row: spelled, ...(doc.verdict === "refused" ? { refused: true as const } : {}) });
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
        room.documents - LOG_FIELD.documents - docs - showing.ranges - named.size * Lineage.DOCS,
      ranges: room.ranges - LOG_FIELD.ranges - showing.ranges - named.size,
      ...(room.taken === true || rows.length > 0 ? { taken: true as const } : {}),
    },
  });
  if (cursor !== null && (await logMoved(db, field, cursor))) return fed(false, true);
  const after = cursor ?? { ts: 0n, seq: 0 };
  if (after.ts <= upTo)
    for await (const doc of db
      .query("fieldLog")
      .withIndex("by_cursor", (q) => q.eq("field", field).eq("ts", after.ts).gt("seq", after.seq)))
      if (!(await read(doc))) return fed(holding);
  for await (const doc of db
    .query("fieldLog")
    .withIndex("by_cursor", (q) => q.eq("field", field).gt("ts", after.ts).lte("ts", upTo)))
    if (!(await read(doc))) return fed(holding);
  return fed(false);
}

/** {@link Tail} */
export function logWithin(room: {
  readonly bytes: number;
  readonly documents: number;
  readonly ranges: number;
}): Allowance {
  const whole =
    room.bytes >= LOG_PAGE.bytes &&
    room.documents >= LOG_PAGE.documents &&
    room.ranges >= LOG_PAGE.ranges;
  return {
    bytes: Math.min(LOG_PAGE.bytes, room.bytes),
    documents: Math.min(LOG_PAGE.documents, room.documents),
    ranges: Math.min(LOG_PAGE.ranges, room.ranges),
    ...(whole ? {} : { taken: true as const }),
  };
}

/** {@link Tail} */
export function logAffords(left: Allowance): boolean {
  return (
    left.documents > LOG_FIELD.documents &&
    left.ranges > LOG_FIELD.ranges &&
    (left.taken !== true || left.bytes > 0)
  );
}

/** {@link Diverged} */
export async function logMoved(db: QueryCtx["db"], field: string, at: Past): Promise<boolean> {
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

/** {@link Seeded} */
export async function logFirst(db: QueryCtx["db"], field: string): Promise<string | undefined> {
  const first = await db
    .query("fieldLog")
    .withIndex("by_dot", (q) =>
      q.eq("field", field).eq("writer", Writer.deployment().hex).eq("counter", 1),
    )
    .first();
  return logSeeded(first?.digest);
}

/** {@link Seeded} */
export async function logSeed(
  db: QueryCtx["db"],
  field: string,
  digest: string,
): Promise<bigint | undefined> {
  const first = await db
    .query("fieldLog")
    .withIndex("by_cursor", (q) => q.eq("field", field))
    .first();
  if (
    first === null ||
    logSeeded(first.digest) !== digest ||
    first.writer !== Writer.deployment().hex ||
    typeof first.ts !== "bigint"
  )
    return undefined;
  const { ts, seq } = first;
  const beside = await db
    .query("fieldLog")
    .withIndex("by_cursor", (q) => q.eq("field", field).eq("ts", ts).gt("seq", seq))
    .first();
  return beside === null ? ts : undefined;
}

/** {@link Stated} */
export async function logDot(
  db: QueryCtx["db"],
  field: string,
  writer: string,
  counter: number,
): Promise<Doc<"fieldLog"> | null> {
  return await db
    .query("fieldLog")
    .withIndex("by_dot", (q) => q.eq("field", field).eq("writer", writer).eq("counter", counter))
    .first();
}

/** {@link Frontier} */
export async function logPrior(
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
  return doc === null ? batched : Row.decode(new Uint8Array(doc.row));
}

/** {@link Listed} */
export function logRanged(row: Row): boolean {
  return row.ops.some(({ path, form }) =>
    (form.kind === "delete" || form.kind === "mark") && path.some((step) => "item" in step)
      ? form.first.writer.hex !== form.last.writer.hex || form.first.clock !== form.last.clock
      : false,
  );
}

/** {@link Frontier} */
export function closedRow(row: Row, prior: Row | undefined): Row {
  if (prior === undefined) return row;
  const stated = new View(row.frontier);
  const joined = stated.union(new View(prior.frontier));
  joined.raise(prior.writer.hex, prior.counter);
  return joined.same(stated)
    ? row
    : new Row(row.writer, row.counter, row.stamp, joined.frontier, row.ops);
}

export function logPast({ ts, seq }: { ts: Doc<"fieldLog">["ts"]; seq: number }): Past {
  return { ts: typeof ts === "bigint" ? ts : OWN, seq };
}

function dotRange(db: QueryCtx["db"], field: string, writer: string, low: number, high: number) {
  return db
    .query("fieldLog")
    .withIndex("by_dot", (q) =>
      q.eq("field", field).eq("writer", writer).gt("counter", low).lte("counter", high),
    );
}

async function rangeDocs(
  db: QueryCtx["db"],
  field: string,
  ranges: readonly (readonly [string, number, number])[],
): Promise<Doc<"fieldLog">[]> {
  const docs = await Promise.all(
    ranges.map(([writer, low, high]) => dotRange(db, field, writer, low, high).collect()),
  );
  return docs.flat();
}

export async function logDots(
  db: QueryCtx["db"],
  field: string,
  ranges: readonly (readonly [string, number, number])[],
): Promise<Logged[]> {
  return (await rangeDocs(db, field, ranges)).map(decodeLogged).sort((a, b) => pastOrder(a, b));
}

/** {@link Moved} */
export async function logEarliest(
  db: QueryCtx["db"],
  field: string,
  ranges: readonly (readonly [string, number, number])[],
): Promise<Logged[]> {
  const docs = await Promise.all(
    ranges.map(([writer, low, high]) => dotRange(db, field, writer, low, high).first()),
  );
  return docs.flatMap((doc) => (doc === null ? [] : [decodeLogged(doc)]));
}

export function pastOrder(a: Past, b: Past): number {
  if (a.ts !== b.ts) return a.ts < b.ts ? -1 : 1;
  return a.seq - b.seq;
}
