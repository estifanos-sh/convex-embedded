/**
 * Lane 6's in-process gate (build5.md §11, the component side of hybrid H): the chunked field's
 * component code (`src/component/chunked`) run over a counted model of Convex's transactions, as
 * hybrid's spike modelled them: a mutation's reads are recorded as Convex records them (the
 * documents it read and each index range up to the last key it yielded), a stale query's are not,
 * and a commit conflicts when a write committed after its snapshot meets its read set. Scheduled
 * jobs are live from their scheduler's commit until their own transaction commits or they exit, an
 * exit being no transaction. Every line is one gate, printed as JSON with what it counted; the run
 * fails when a gate's verdict does.
 *
 * - `race`: the owner chain under random interleavings, with stale snapshots and exits that land
 *   after their reads, at `w` writers and `10w`: every row folded, every insert exactly once, OCC
 *   by pair;
 * - `own`: a check older than its writer's last call, read again in the push's transaction, and
 *   its red control that trusts it (log.yaml, Behind);
 * - `corrected`: a correction past the chunks its check read, at the check's control version and
 *   with that version moved (Behind);
 * - `markers`: push × settle with markers inserted by the fold and forgotten by the push;
 * - `flips`: per-record flips with the `(row, counter)` cursor and a replaced record (§4.1);
 * - `held`: a counter repeat injected at the fold (§4.3), and its skip control, which must be red;
 * - `adopt`: the dashboard patch, restore, forged-ahead version, snapshot restore, erased entry with
 *   live rows, and an idle field read by 100 holders (§2);
 * - `status`: the status query's ranges at F = 3 and 3,000 fields, its re-runs a fold, and the stall
 *   at 20 and 2,300 calls (§3);
 * - `page`: a page of P = 2,000 rows and the chunk answers a change reports (§2.6);
 * - `halving`: failed folds to isolate one bad record inside a row, at N and 10N (§8);
 * - `wedged`: a failure no record ends wedges the field under the code's pair (Wedged);
 * - `collected`: a deleted note's field past one slice of rows (Collected);
 * - `fold-cost`: one fold of 40 writers' rows, its reads and writes a record (T2): one document
 *   written a record, its row's delete, past a fold's own few;
 * - `hosted`: a hosted burst past 1,000 fields through the table pass (§8);
 * - `hosted-fold`: a hosted run whose fields fold between its reads and its commit, `S` stale, and
 *   the red controls reading `S` or the row in its transaction (Behind);
 * - `updated`: `updatedAt` patches × folds, against a plain control (§6);
 * - `kinds-cost`: one push and its fold on a field of each kind at N and 10N items, the documents
 *   each reads, text the control (Principle 7), its handler as sent and correcting;
 * - `last`: a deferred call committed between a holding push's snapshot and its commit, per kind:
 *   the settled value is commit order's and the push folds its own row, running again past the
 *   call where order can tell (Last);
 * - `unfolded`: a push's check past 100 and 1,000 own unfolded rows, of an unstarted field and a
 *   started one: the state the writer's last call kept, never a document a row (Applied);
 * - `replaced`: a call of 40 and 400 records, 8 prepared at a time and each replaced: its rebuilds
 *   stand on the state it kept where it held none pending, never on every record it logged
 *   (Applied).
 */
import { CommitTsPlaceholder, type GenericId } from "convex/values";

import { Answers } from "../../src/component/chunked/answer";
import { Chain } from "../../src/component/chunked/chain";
import { Check } from "../../src/component/chunked/check";
import { FurtherReads } from "../../src/component/chunked/further";
import { Head } from "../../src/component/chunked/head";
import { Snapshot } from "../../src/component/chunked/snapshot";
import { Field } from "../../src/component/chunked/field";
import { FLIPS, Folding } from "../../src/component/chunked/fold";
import { Hosting } from "../../src/component/chunked/hosted";
import { Log } from "../../src/component/chunked/log";
import { Tabled } from "../../src/component/chunked/pass";
import { type Logged, Records } from "../../src/component/chunked/records";
import type { Chunked, Document, Fields, Patch, Store } from "../../src/component/chunked/store";
import { type Pair, type Version, digest } from "../../src/component/chunked/version";
import type { Doc, Id } from "../../src/component/server";
import { EmbeddedInvariantError } from "../../src/lib/error";
import type { Value } from "convex/values";

import { Addressed } from "../../src/component/chunked/addressed";
import { componentsGeneric, getFunctionName } from "convex/server";
import { Row } from "../../src/sequence/chunk/op";
import { Chunk } from "../../src/sequence/chunk/codec";
import { Ids } from "../../src/sequence/chunk/items";
import { Slots } from "../../src/sequence/chunk/slots";
import { defineEmbeddedSchema, replicatedTable } from "../../src/schema";
import { e } from "../../src/schema/values";
import { Heads } from "../../src/server/heads";
import { Registers } from "../../src/component/sequenced/keyed";
import { Routes } from "../../src/component/sequenced/route";
import { Nested } from "./nested";
import { Store as Docs } from "./store";
import { Installation } from "../../src/server/installation";
import type { Pushed as Record0 } from "../../src/server/batch";
import type { Edited } from "../../src/sequence/chunk/fold";
import { Author } from "../../src/sequence/chunk/key";
import type { Op } from "../../src/sequence/chunk/op";
import { Writer } from "../../src/sequence/id";
import { Values } from "../../src/sequence/values";
import type { Kind as Declared } from "../../src/sequence/schema";
import type { Cursor } from "../../src/component/chunked/version";

const TEXT: Declared = { kind: "text" };

/** A text's ops as the one container they land in. */
const rooted = (ops: readonly Op[]): Edited[] => (ops.length === 0 ? [] : [{ address: [], ops }]);

const flat = (edits: readonly Edited[]): Op[] => edits.flatMap((edited) => edited.ops);

/** `render(S)` of a head whose documents were all read. */
const rendered = async (head: Head): Promise<Value> => {
  const value = await head.render();
  if (value === undefined) throw new EmbeddedInvariantError("gate: a head read whole unrendered");
  return value;
};

/** A text field's value, which every value this gate writes is. */
const textual = (value: Value): string => {
  if (typeof value !== "string") throw new EmbeddedInvariantError("gate: a text that is no string");
  return value;
};

/** A text handler as the check runs it, over the field's value. */
const over =
  (handler: (argument: string) => string) =>
  (argument: Value): Value =>
    handler(textual(argument));

/** k4fix's seeded generator. */
class Random {
  constructor(private state: number) {}

  next(): number {
    this.state = (this.state + 0x6d2b79f5) >>> 0;
    let t = this.state;
    t = Math.imul(t ^ (t >>> 15), t | 1);
    t ^= t + Math.imul(t ^ (t >>> 7), t | 61);
    return ((t ^ (t >>> 14)) >>> 0) / 4294967296;
  }

  below(n: number): number {
    return Math.floor(this.next() * n);
  }

  pick<T>(from: readonly T[]): T {
    const at = from[this.below(from.length)];
    if (at === undefined) throw new EmbeddedInvariantError("gate: a pick from nothing");
    return at;
  }
}

type Key = readonly (bigint | number | string | boolean | undefined)[];

const rank = (value: bigint | number | string | boolean | undefined): number =>
  value === undefined ? 0 : typeof value === "boolean" ? 1 : typeof value === "string" ? 3 : 2;

const compare = (a: Key, b: Key): number => {
  for (let at = 0; at < Math.max(a.length, b.length); at++) {
    const x = a[at];
    const y = b[at];
    if (rank(x) !== rank(y)) return rank(x) - rank(y);
    if (x === y || x === undefined || y === undefined) continue;
    return x < y ? -1 : 1;
  }
  return 0;
};

const size = (value: unknown): number => {
  if (value instanceof ArrayBuffer) return value.byteLength;
  if (typeof value === "string") return value.length;
  if (typeof value === "number" || typeof value === "bigint") return 8;
  if (Array.isArray(value)) return value.reduce((n: number, each) => n + size(each), 0);
  if (typeof value === "object" && value !== null)
    return Object.entries(value).reduce((n, [key, each]) => n + key.length + size(each), 0);
  return 1;
};

/** What one transaction read and wrote, as Convex's function log reports it. */
class Spent {
  docs = 0;
  ranges = 0;
  bytes = 0;
  written = 0;
  wrote = 0;
}

interface Doc0 {
  readonly _id: string;
  readonly _creationTime: number;
}

/** One table's versions, its commits after each snapshot, and each open transaction's writes. */
class Table<D> {
  readonly versions = new Map<string, { ts: bigint; doc: D | null }[]>();
  readonly commits: { ts: bigint; id: string; before: D | null; after: D | null }[] = [];
  readonly pending = new Map<number, Map<string, D | null>>();

  constructor(
    readonly name: string,
    private readonly resolve: (doc: D, ts: bigint) => D,
  ) {}

  #at(id: string, ts: bigint): D | null {
    const versions = this.versions.get(id);
    if (versions === undefined) return null;
    for (let at = versions.length - 1; at >= 0; at--) {
      const version = versions[at];
      if (version !== undefined && version.ts <= ts) return version.doc;
    }
    return null;
  }

  read(txn: Txn, id: string): D | null {
    const mine = this.pending.get(txn.id);
    const doc = mine?.has(id) === true ? (mine.get(id) ?? null) : this.#at(id, txn.snapshot);
    txn.spent.docs += 1;
    txn.spent.bytes += size(doc);
    txn.reads.push((since) => this.hit(since, (_, each) => each === id));
    return doc;
  }

  /** The documents matching `range`, by `key`, at most `limit`; the read recorded to the last
   * yielded key when the limit ended it, as Convex records a `take` that stopped at its limit. */
  scan(txn: Txn, range: (doc: D) => boolean, key: (doc: D) => Key, limit?: number): D[] {
    const mine = this.pending.get(txn.id);
    const all: { id: string; doc: D }[] = [];
    for (const id of this.versions.keys()) {
      if (mine?.has(id) === true) continue;
      const doc = this.#at(id, txn.snapshot);
      if (doc !== null && range(doc)) all.push({ id, doc });
    }
    if (mine !== undefined)
      for (const [id, doc] of mine) if (doc !== null && range(doc)) all.push({ id, doc });
    all.sort((a, b) => compare([...key(a.doc), a.id], [...key(b.doc), b.id]));
    const out = limit === undefined ? all : all.slice(0, limit);
    txn.spent.ranges += 1;
    txn.spent.docs += out.length;
    for (const each of out) txn.spent.bytes += size(each.doc);
    const last = limit !== undefined && out.length === limit ? out[out.length - 1] : undefined;
    const upto = last === undefined ? undefined : [...key(last.doc), last.id];
    txn.reads.push((since) =>
      this.hit(
        since,
        (doc, id) => range(doc) && (upto === undefined || compare([...key(doc), id], upto) <= 0),
      ),
    );
    return out.map((each) => each.doc);
  }

  hit(snapshot: bigint, test: (doc: D, id: string) => boolean): bigint | undefined {
    let first: bigint | undefined;
    for (let at = this.commits.length - 1; at >= 0; at--) {
      const commit = this.commits[at];
      if (commit === undefined || commit.ts <= snapshot) break;
      if (
        (commit.before !== null && test(commit.before, commit.id)) ||
        (commit.after !== null && test(commit.after, commit.id))
      )
        first = commit.ts;
    }
    return first;
  }

  write(txn: Txn, id: string, doc: D | null): void {
    let mine = this.pending.get(txn.id);
    if (mine === undefined) {
      mine = new Map();
      this.pending.set(txn.id, mine);
      txn.tables.push(this);
    }
    mine.set(id, doc);
    txn.spent.written += 1;
    txn.spent.wrote += size(doc);
  }

  /** The transaction's own view of `id`, unrecorded. */
  peek(txn: Txn, id: string): D | null {
    const mine = this.pending.get(txn.id);
    return mine?.has(id) === true ? (mine.get(id) ?? null) : this.#at(id, txn.snapshot);
  }

  commit(txn: Txn, ts: bigint): void {
    const mine = this.pending.get(txn.id);
    this.pending.delete(txn.id);
    if (mine === undefined) return;
    for (const [id, written] of mine) {
      const doc = written === null ? null : this.resolve(written, ts);
      const before = this.#at(id, ts);
      let versions = this.versions.get(id);
      if (versions === undefined) {
        versions = [];
        this.versions.set(id, versions);
      }
      versions.push({ ts, doc });
      this.commits.push({ ts, id, before, after: doc });
    }
  }

  drop(txn: Txn): void {
    this.pending.delete(txn.id);
  }

  /** Every live document now. */
  get now(): D[] {
    const out: D[] = [];
    for (const versions of this.versions.values()) {
      const last = versions[versions.length - 1];
      if (last?.doc !== null && last !== undefined) out.push(last.doc);
    }
    return out;
  }
}

interface Rollback {
  commit(txn: Txn, ts: bigint): void;
  drop(txn: Txn): void;
}

type Kind = "push" | "push again" | "settle" | "hosted" | "edit" | "query" | "outside" | "pass";

class Txn {
  /** Each read: the commit timestamp of the first later write that meets it. */
  readonly reads: ((since: bigint) => bigint | undefined)[] = [];
  readonly tables: Rollback[] = [];
  readonly spent = new Spent();
  readonly jobs: Job[] = [];
  failed = false;
  against = "";

  constructor(
    readonly id: number,
    readonly kind: Kind,
    readonly snapshot: bigint,
  ) {}
}

interface Job {
  readonly id: string;
  readonly kind: "wake" | "link" | "pass";
  readonly field: string;
  readonly after?: string;
  created: bigint;
  ended?: bigint;
}

interface Note extends Doc0 {
  readonly body: string;
  readonly embedded?: Version;
  readonly updatedAt: number;
}

type Tables = { readonly [K in Chunked]: Table<Document<K>> };

const commitTs = new CommitTsPlaceholder();
const POISON = "\u{1F480}";
const poisoned = new TextEncoder().encode(POISON);

const holds = (bytes: ArrayBuffer, needle: Uint8Array): boolean => {
  const hay = new Uint8Array(bytes);
  outer: for (let at = 0; at + needle.length <= hay.length; at++) {
    for (let k = 0; k < needle.length; k++) if (hay[at + k] !== needle[k]) continue outer;
    return true;
  }
  return false;
};

/** The bench's ids, which Convex's `GenericId` brands. */
const branded = <T extends string>(id: string): GenericId<T> =>
  // oxlint-disable-next-line typescript/no-unsafe-type-assertion
  id as GenericId<T>;

const system = <D>(value: object, id: string, at: number): D =>
  // oxlint-disable-next-line typescript/no-unsafe-type-assertion
  ({ ...value, _id: id, _creationTime: at }) as D;

class Db {
  clock = 1n;
  #ids = 0;
  #txns = 0;
  readonly jobs = new Map<string, Job>();
  readonly ready: string[] = [];
  readonly occ = new Map<string, number>();
  readonly spent: { kind: Kind; spent: Spent }[] = [];
  readonly kinds = new Map<bigint, Kind>();
  readonly tables: Tables;
  readonly notes = new Table<Note>("notes", (doc) => doc);
  /** Fails a settle transaction whose written chunks hold the poison char (`halving`). */
  poison = false;

  constructor() {
    const plain = <D extends Doc0>(name: string): Table<D> => new Table<D>(name, (doc) => doc);
    this.tables = {
      chunkHeads: new Table<Doc<"chunkHeads">>("chunkHeads", (doc, ts) =>
        doc.bound === undefined || typeof doc.bound === "bigint" ? doc : { ...doc, bound: ts },
      ),
      chunkBodies: plain("chunkBodies"),
      chunkMaps: plain("chunkMaps"),
      chunkNames: plain("chunkNames"),
      chunkRows: new Table<Doc<"chunkRows">>("chunkRows", (doc, ts) =>
        typeof doc.ts === "bigint" ? doc : { ...doc, ts },
      ),
      chunkMarkers: plain("chunkMarkers"),
      chunkHosted: plain("chunkHosted"),
      chunkApplied: plain("chunkApplied"),
      admissions: plain("admissions"),
    };
  }

  id(table: string): string {
    this.#ids += 1;
    return `${table}:${this.#ids}`;
  }

  open(kind: Kind, snapshot = this.clock): Txn {
    this.#txns += 1;
    return new Txn(this.#txns, kind, snapshot);
  }

  schedule(txn: Txn, kind: Job["kind"], field: string, after?: string): string {
    const id = this.id("job");
    txn.jobs.push({ id, kind, field, ...(after === undefined ? {} : { after }), created: 0n });
    return id;
  }

  cancel(txn: Txn, id: string): void {
    const at = txn.jobs.findIndex((job) => job.id === id);
    if (at >= 0) txn.jobs.splice(at, 1);
  }

  /** Commits, or keeps the kind of the commit it conflicted with in `txn.against`. */
  commit(txn: Txn): boolean {
    let against: bigint | undefined;
    for (const read of txn.reads) {
      const hit = read(txn.snapshot);
      if (hit !== undefined && (against === undefined || hit < against)) against = hit;
    }
    if (against !== undefined) {
      for (const table of txn.tables) table.drop(txn);
      txn.against = this.kinds.get(against) ?? "?";
      return false;
    }
    this.clock += 1n;
    const ts = this.clock;
    this.kinds.set(ts, txn.kind);
    for (const table of txn.tables) table.commit(txn, ts);
    for (const job of txn.jobs) {
      job.created = ts;
      this.jobs.set(job.id, job);
      this.ready.push(job.id);
    }
    this.spent.push({ kind: txn.kind, spent: txn.spent });
    return true;
  }

  drop(txn: Txn): void {
    for (const table of txn.tables) table.drop(txn);
  }

  conflict(kind: Kind, against: string): void {
    const pair = `${kind}×${against}`;
    this.occ.set(pair, (this.occ.get(pair) ?? 0) + 1);
  }

  /** A job is live at `snapshot` from its scheduler's commit until it ends. */
  live(id: string, snapshot: bigint): boolean {
    const job = this.jobs.get(id);
    return (
      job !== undefined &&
      job.created <= snapshot &&
      (job.ended === undefined || job.ended > snapshot)
    );
  }

  end(id: string): void {
    const job = this.jobs.get(id);
    if (job === undefined || job.ended !== undefined) return;
    this.clock += 1n;
    job.ended = this.clock;
  }

  /** The kind of the committed transaction `txn` conflicted with. */
  against(txn: Txn): string {
    return txn.against;
  }
}

/** {@link Store} over the model, recording what Convex records. */
class ModelStore implements Store {
  constructor(
    private readonly db: Db,
    private readonly txn: Txn,
  ) {}

  get snapshot(): bigint {
    return this.txn.snapshot;
  }

  get commit(): CommitTsPlaceholder {
    return commitTs;
  }

  nonce(): string {
    return this.db.id("nonce");
  }

  #first<T extends Chunked>(
    table: T,
    range: (doc: Document<T>) => boolean,
    key: (doc: Document<T>) => Key,
  ): Promise<Document<T> | null> {
    return Promise.resolve(this.#table(table).scan(this.txn, range, key, 1)[0] ?? null);
  }

  #table<T extends Chunked>(table: T): Table<Document<T>> {
    return this.db.tables[table];
  }

  head(field: string) {
    return this.#first(
      "chunkHeads",
      (doc) => doc.field === field,
      (doc) => [doc.field],
    );
  }

  body(field: string, inc: number) {
    return this.#first(
      "chunkBodies",
      (doc) => doc.field === field && doc.inc === inc,
      (doc) => [doc.field, doc.inc],
    );
  }

  map(field: string, inc: number) {
    return this.#first(
      "chunkMaps",
      (doc) => doc.field === field && doc.inc === inc,
      (doc) => [doc.field, doc.inc],
    );
  }

  name(field: string, writer: string) {
    return this.#first(
      "chunkNames",
      (doc) => doc.field === field && doc.writer === writer,
      (doc) => [doc.field, doc.writer],
    );
  }

  bodies(field: string) {
    return Promise.resolve(
      this.db.tables.chunkBodies.scan(
        this.txn,
        (doc) => doc.field === field,
        (doc) => [doc.inc],
      ),
    );
  }

  maps(field: string) {
    return Promise.resolve(
      this.db.tables.chunkMaps.scan(
        this.txn,
        (doc) => doc.field === field,
        (doc) => [doc.inc],
      ),
    );
  }

  names(field: string) {
    return Promise.resolve(
      this.db.tables.chunkNames.scan(
        this.txn,
        (doc) => doc.field === field,
        (doc) => [doc.writer],
      ),
    );
  }

  rows(field: string, cursor: Cursor, upto: bigint, limit: number) {
    const ts = (doc: Doc<"chunkRows">): bigint => (typeof doc.ts === "bigint" ? doc.ts : upto + 1n);
    return Promise.resolve(
      this.db.tables.chunkRows.scan(
        this.txn,
        (doc) =>
          doc.field === field &&
          ts(doc) >= cursor.ts &&
          ts(doc) <= upto &&
          !(ts(doc) === cursor.ts && doc.seq <= cursor.seq),
        (doc) => [ts(doc), doc.seq],
        limit,
      ),
    );
  }

  oldest(field: string, cursor: Cursor) {
    return this.#first(
      "chunkRows",
      (doc) =>
        doc.field === field &&
        (typeof doc.ts !== "bigint" || doc.ts >= cursor.ts) &&
        !(doc.ts === cursor.ts && doc.seq <= cursor.seq),
      (doc) => [typeof doc.ts === "bigint" ? doc.ts : undefined, doc.seq],
    );
  }

  own(field: string, writer: string) {
    return Promise.resolve(
      this.db.tables.chunkRows.scan(
        this.txn,
        (doc) => doc.field === field && doc.writer === writer,
        (doc) => [typeof doc.ts === "bigint" ? doc.ts : undefined, doc.seq],
      ),
    );
  }

  status(field: string, writer: string) {
    return this.#first(
      "chunkRows",
      (doc) => doc.field === field && doc.writer === writer,
      (doc) => [typeof doc.ts === "bigint" ? doc.ts : undefined, doc.seq],
    );
  }

  row(id: Id<"chunkRows">) {
    return Promise.resolve(this.db.tables.chunkRows.read(this.txn, id));
  }

  newest(field: string, writer: string) {
    return this.#first(
      "chunkRows",
      (doc) => doc.field === field && doc.writer === writer,
      (doc) => [typeof doc.ts === "bigint" ? -doc.ts : undefined, -doc.seq],
    );
  }

  applied(field: string, writer: string) {
    return this.#first(
      "chunkApplied",
      (doc) => doc.field === field && doc.writer === writer,
      (doc) => [doc.field, doc.writer],
    );
  }

  states(field: string) {
    return Promise.resolve(
      this.db.tables.chunkApplied.scan(
        this.txn,
        (doc) => doc.field === field,
        (doc) => [doc.writer],
      ),
    );
  }

  markers(writer: string) {
    return Promise.resolve(
      this.db.tables.chunkMarkers.scan(
        this.txn,
        (doc) => doc.writer === writer,
        () => [],
      ),
    );
  }

  marker(id: Id<"chunkMarkers">) {
    return Promise.resolve(this.db.tables.chunkMarkers.read(this.txn, id));
  }

  hosted(field: string) {
    return this.#first(
      "chunkHosted",
      (doc) => doc.field === field,
      () => [],
    );
  }

  async hostedField(table: string, after: string | undefined) {
    const row = await this.#first(
      "chunkRows",
      (doc) => doc.hosted === table && (after === undefined || doc.field > after),
      (doc) => [doc.field, typeof doc.ts === "bigint" ? doc.ts : undefined, doc.seq],
    );
    return row?.field;
  }

  admission(writer: string) {
    return this.#first(
      "admissions",
      (doc) => doc.writer === writer,
      () => [],
    );
  }

  insert<T extends Chunked>(table: T, value: Fields<T>): Promise<Id<T>> {
    const id = this.db.id(table);
    this.#guard(table, value);
    this.#table(table).write(this.txn, id, system<Document<T>>(value, id, Number(this.db.clock)));
    return Promise.resolve(branded<T>(id));
  }

  patch<T extends Chunked>(table: T, id: Id<T>, value: Patch<T>): Promise<void> {
    const held = this.#table(table).peek(this.txn, id);
    if (held === null) throw new EmbeddedInvariantError(`gate: a patch of ${table} ${id} absent`);
    this.#guard(table, value);
    const next: Record<string, unknown> = { ...held };
    for (const [key, each] of Object.entries(value))
      if (each === undefined) delete next[key];
      else next[key] = each;
    this.#table(table).write(this.txn, id, system<Document<T>>(next, id, held._creationTime));
    return Promise.resolve();
  }

  delete<T extends Chunked>(table: T, id: Id<T>): Promise<void> {
    this.#table(table).write(this.txn, id, null);
    return Promise.resolve();
  }

  #guard(table: Chunked, value: object): void {
    if (!this.db.poison || this.txn.kind !== "settle") return;
    for (const each of Object.values(value))
      if (
        each instanceof ArrayBuffer &&
        (table === "chunkBodies" || table === "chunkHeads") &&
        holds(each, poisoned)
      )
        this.txn.failed = true;
  }
}

/** A device: its writer, its mint counter, and the records it keyed. */
class Device {
  readonly writer: Writer;
  minted = 0;
  counter = 0;
  /** Every char it inserted, for the oracle. */
  readonly typed: string[] = [];
  last = 0n;
  pair: Pair | undefined;

  constructor(
    readonly index: number,
    readonly app: App,
  ) {
    this.writer = Writer.replica(`component gate device ${index}`);
  }

  get hex(): string {
    return this.writer.hex;
  }

  /** A char only this device types. */
  char(): string {
    const code = 0x4e00 + this.index * 512 + (this.typed.length % 512);
    const c = String.fromCodePoint(code);
    this.typed.push(c);
    return c;
  }
}

interface Pushed {
  readonly verdicts: string[];
  readonly logged: number;
}

/** The bench app: notes whose `body` is chunked, its push, its settle and its hosted writes,
 * shaped as the generated module (`server/settle.ts`): one component call an op. */
class App {
  readonly db = new Db();
  readonly random: Random;
  readonly code = { code: "component", digest: "settle" };
  folds = 0;
  failed = 0;
  exits = new Map<string, number>();
  idle = 0;
  pushes = 0;
  /** How many commits a job's stale snapshot may predate the commit that scheduled it. */
  predate = 0n;
  /** Stale reads that predated what they must trust: a push's check older than the state its
   * device keyed against or its writer's last call, a job's older than its own schedule. */
  behind = 0;
  /** Pushes whose correction needed chunks no snapshot at their check's control answered. */
  unread = 0;
  /** The red control of `own`: a push trusts a check older than its writer's last call. */
  trusting = false;

  constructor(seed: number) {
    this.random = new Random(seed);
  }

  note(id: string, body: string): void {
    const txn = this.db.open("outside");
    this.db.notes.write(txn, id, system<Note>({ body, updatedAt: 0 }, id, 0));
    if (!this.db.commit(txn)) throw new EmbeddedInvariantError("gate: a note unwritten");
  }

  /** An outside write of a note, the dashboard's or an import's. */
  outside(
    id: string,
    change: (note: Note) => Partial<Note> & { embedded?: Version | undefined },
  ): void {
    const txn = this.db.open("outside");
    const note = this.db.notes.read(txn, id);
    if (note === null) throw new EmbeddedInvariantError("gate: an outside write of no note");
    const next: Record<string, unknown> = { ...note, ...change(note) };
    if ("embedded" in next && next.embedded === undefined) delete next.embedded;
    this.db.notes.write(txn, id, system<Note>(next, id, note._creationTime));
    if (!this.db.commit(txn)) this.db.conflict("outside", this.db.against(txn));
  }

  #admission(txn: Txn, writer: string): Doc<"admissions"> {
    const held = this.db.tables.admissions.scan(
      txn,
      (doc) => doc.writer === writer,
      () => [],
      1,
    )[0];
    if (held !== undefined) return held;
    const id = this.db.id("admissions");
    const doc = system<Doc<"admissions">>({ writer, clock: 0, readyThrough: 0 }, id, 0);
    this.db.tables.admissions.write(txn, id, doc);
    return doc;
  }

  /** The device's state of a field on `snapshot`, every chunk read (a check reads them all when
   * the row is not the chunks'), with its own unfolded rows over it. */
  async view(device: Device, field: string, snapshot: bigint): Promise<Head> {
    const stale = this.db.open("query", snapshot);
    const note = this.db.notes.read(stale, field);
    const value = note?.body ?? "";
    const asked = { field, kind: TEXT, writer: device.hex, digest: digest(value), ops: [] };
    const snap = await new Check(new ModelStore(this.db, stale)).read({ ...asked, digest: "" });
    return await Head.open(snap, asked, TEXT, value);
  }

  /** A device's ops taking its view to `edit(view)`, spelled as its row logs them. */
  async edit(
    device: Device,
    field: string,
    edit: (text: string) => string,
    snapshot?: bigint,
  ): Promise<Op[]> {
    const at = snapshot ?? this.db.clock;
    const head = await this.view(device, field, at);
    await head.field.all();
    const counter = { next: device.minted };
    const edits = head.field.diff(
      edit(textual(await rendered(head))),
      Author.device(head.own),
      counter,
    );
    device.minted = counter.next;
    return flat(Field.spell(edits, head.own));
  }

  /** One push of `records` on `field`, each its ops and its handler's write, at a stale snapshot
   * at or past the device's last push. */
  async push(
    device: Device,
    field: string,
    records: readonly { ops: readonly Op[]; handler?: (argument: string) => string }[],
    options: {
      snapshot?: bigint;
      forget?: Id<"chunkMarkers">[];
      pair?: Pair;
      /** Runs between the push's reads and its commit: another transaction's whole life. */
      between?: () => Promise<void>;
      /** The snapshot the correction's further chunks are read on, the check's by default. */
      further?: bigint;
    } = {},
  ): Promise<Pushed> {
    for (let attempt = 0; ; attempt++) {
      const floor = device.last > this.predate ? device.last - this.predate : 1n;
      const snapshot =
        options.snapshot ?? floor + BigInt(this.random.below(Number(this.db.clock - floor) + 1));
      const stale = this.db.open("query", snapshot);
      const ops = records.map((record) => Addressed.encode(rooted(record.ops)).slice().buffer);
      const read = async (txn: Txn, whole: boolean) => {
        const note = this.db.notes.read(txn, field);
        const value = note?.body ?? "";
        const asked = { field, kind: TEXT, writer: device.hex, digest: digest(value), ops, whole };
        return {
          note,
          value,
          asked,
          snap: await new Check(new ModelStore(this.db, txn)).read(asked),
        };
      };
      const txn = this.db.open("push");
      const admission = this.#admission(txn, device.hex);
      const further = new FurtherReads(
        new ModelStore(this.db, this.db.open("query", options.further ?? stale.snapshot)),
      );
      let again = false;
      const judge = async (whole: boolean) => {
        let checked = await read(stale, whole);
        const behind = this.trusting
          ? checked.snap.behind === true
          : await new Snapshot(checked.snap).behind(device.hex, admission.logged);
        if (behind) {
          this.behind += 1;
          again = true;
          checked = await read(txn, whole);
        }
        const { note, value, asked, snap } = checked;
        const head = await Head.open(snap, asked, TEXT, value, further);
        const verdicts: string[] = [];
        const logged: Logged[] = [];
        const pair = options.pair ?? device.pair;
        const restored = head.restored(pair, note?.embedded);
        for (const record of records) {
          const counter =
            device.counter +
            logged.length +
            verdicts.filter((v) => v !== "applied" && v !== "replaced").length;
          if (restored) {
            verdicts.push("EMBEDDED_REJECTED");
            continue;
          }
          const verdict = await head.verdict(
            counter,
            rooted(record.ops),
            over(record.handler ?? ((argument) => argument)),
          );
          if (verdict.kind === "unread") return undefined;
          if (verdict.kind === "refused") verdicts.push(verdict.code);
          else {
            verdicts.push(verdict.kind);
            logged.push(verdict.logged);
          }
        }
        return { head, verdicts, logged, pair };
      };
      const first0 = await judge(false);
      if (first0 === undefined) this.unread += 1;
      const judged = first0 ?? (await judge(true));
      if (judged === undefined) throw new EmbeddedInvariantError("gate: a whole S unread");
      const { head, verdicts, logged, pair } = judged;
      const store = new ModelStore(this.db, txn);
      this.db.tables.admissions.write(txn, admission._id, {
        ...admission,
        clock: admission.clock + 1,
      });
      const first = logged[0];
      const last = logged[logged.length - 1];
      if (first !== undefined && last !== undefined) {
        const wake = this.db.schedule(txn, "wake", field);
        await new Log(store).write({
          writer: device.hex,
          rows: [
            {
              field,
              records: new Records(logged).encode().slice().buffer,
              last: last.counter,
              wake,
              ...(pair === undefined ? {} : { pair }),
              ...(head.kept === undefined ? {} : { kept: head.kept }),
            },
          ],
          forget: options.forget ?? [],
          deployed: head.counter,
        });
      } else if ((options.forget ?? []).length > 0)
        await new Log(store).write({ writer: device.hex, rows: [], forget: options.forget ?? [] });
      if (attempt === 0) await options.between?.();
      if (!this.db.commit(txn)) {
        this.db.conflict(again ? "push again" : "push", this.db.against(txn));
        if (attempt > 64) throw new EmbeddedInvariantError("gate: a push retried past 64");
        continue;
      }
      device.counter += records.length;
      device.last = this.db.clock;
      this.pushes += 1;
      return { verdicts, logged: logged.length };
    }
  }

  /** Runs a ready job: its stale decision, then (unless it exits) its fold transaction. */
  async job(id: string, snapshot?: bigint, between?: () => Promise<void>): Promise<void> {
    const job = this.db.jobs.get(id);
    if (job === undefined || job.ended !== undefined) return;
    const from = job.created > this.predate ? job.created - this.predate : 1n;
    const at = snapshot ?? from + BigInt(this.random.below(Number(this.db.clock - from) + 1));
    const decide = async (snapshot: bigint) => {
      const stale = this.db.open("query", snapshot);
      const driving = await new Answers(new ModelStore(this.db, stale)).driving(job.field);
      return new Chain(this.code).decide(driving, id, (other) => this.db.live(other, snapshot));
    };
    let decision = await decide(at);
    if (decision.kind === "behind") {
      this.behind += 1;
      decision = await decide(this.db.clock);
    }
    if (decision.kind === "exit") {
      this.exits.set(decision.why, (this.exits.get(decision.why) ?? 0) + 1);
      await between?.();
      this.db.end(id);
      return;
    }
    await this.fold(id, job.field, between);
  }

  async fold(id: string, field: string, between?: () => Promise<void>): Promise<void> {
    this.flying.set(field, (this.flying.get(field) ?? 0) + 1);
    this.flown = Math.max(this.flown, this.flying.get(field) ?? 0);
    try {
      await this.#fold(id, field, between);
    } finally {
      this.flying.set(field, (this.flying.get(field) ?? 1) - 1);
    }
  }

  /** Folds in flight a field now, and the most ever. */
  readonly flying = new Map<string, number>();
  flown = 0;

  /** Fields with a row past the cursor and no live job that will reach it. */
  get stranded(): number {
    const live = new Set<string>();
    for (const job of this.db.jobs.values()) if (job.ended === undefined) live.add(job.field);
    const fields = new Set(this.db.tables.chunkRows.now.map((row) => row.field));
    let n = 0;
    for (const field of fields) if (!live.has(field)) n += 1;
    return n;
  }

  async #fold(id: string, field: string, between?: () => Promise<void>): Promise<void> {
    for (let attempt = 0; ; attempt++) {
      const txn = this.db.open("settle");
      const note = this.db.notes.read(txn, field);
      const link = this.db.schedule(txn, "link", field);
      const asked = {
        field,
        table: "notes",
        rowId: field,
        name: "body",
        kind: TEXT,
        ...(note === null ? {} : { value: note.body }),
        rest: 64,
        ...(note?.embedded === undefined ? {} : { entry: note.embedded }),
        job: link,
      };
      const answer = await new Folding(new ModelStore(this.db, txn)).run(asked);
      if (txn.failed) {
        this.db.drop(txn);
        this.failed += 1;
        const retry = this.db.open("settle");
        const { job: _, ...narrowing } = asked;
        await new Folding(new ModelStore(this.db, retry)).narrow(narrowing, this.code);
        this.db.schedule(retry, "link", field);
        if (!this.db.commit(retry)) this.db.conflict("settle", this.db.against(retry));
        this.db.end(id);
        return;
      }
      if (answer.kind === "folded" && note !== null)
        this.db.notes.write(
          txn,
          field,
          system<Note>(
            { ...note, body: textual(answer.value), embedded: answer.version },
            field,
            note._creationTime,
          ),
        );
      else if (answer.kind !== "collected" || !answer.more) this.db.cancel(txn, link);
      if (attempt === 0) await between?.();
      if (!this.db.commit(txn)) {
        this.db.conflict("settle", this.db.against(txn));
        if (attempt > 64) throw new EmbeddedInvariantError("gate: a fold retried past 64");
        continue;
      }
      if (answer.kind === "folded") this.folds += 1;
      else this.idle += 1;
      this.db.end(id);
      return;
    }
  }

  /** Runs every ready job in a random order until none is left. */
  async drain(limit = 1_000_000): Promise<number> {
    let ran = 0;
    while (this.db.ready.length > 0 && ran < limit) {
      const at = this.random.below(this.db.ready.length);
      const [id] = this.db.ready.splice(at, 1);
      if (id === undefined) continue;
      const job = this.db.jobs.get(id);
      if (job?.kind === "pass") await this.pass(id);
      else await this.job(id);
      ran += 1;
    }
    return ran;
  }

  /** The table pass: one stale read, then at most `line` field wakes and itself for the rest. */
  async pass(id: string, line = 800): Promise<void> {
    const job = this.db.jobs.get(id);
    if (job === undefined) return;
    const stale = this.db.open("query");
    const fields = await new Tabled(new ModelStore(this.db, stale)).fields(
      "notes",
      job.after,
      line + 1,
    );
    const txn = this.db.open("pass");
    for (const field of fields.slice(0, line)) this.db.schedule(txn, "wake", field);
    const rest = fields[line];
    const lastWoken = fields[line - 1];
    if (rest !== undefined && lastWoken !== undefined)
      this.db.schedule(txn, "pass", "notes", lastWoken);
    this.scheduled = Math.max(this.scheduled, txn.jobs.length);
    if (!this.db.commit(txn)) this.db.conflict("pass", this.db.against(txn));
    this.db.end(id);
  }

  scheduled = 0;

  /** A hosted run writing `values` into its notes in one mutation: one table wake. `S` is read on
   * the run's stale snapshot, or in its transaction (`within`); the row on the stale snapshot
   * (`row: "stale"`) or in the transaction. `between` runs between its reads and its commit. */
  async hosted(
    values: ReadonlyMap<string, string>,
    options: { within?: boolean; row?: "stale"; between?: () => Promise<void> } = {},
  ): Promise<number> {
    const stale = this.db.open("query");
    const txn = this.db.open("hosted");
    let rows = 0;
    for (const [field, written] of values) {
      const note = this.db.notes.read(options.row === "stale" ? stale : txn, field);
      if (note === null) continue;
      const snap =
        options.within === true
          ? undefined
          : await Hosting.read(new ModelStore(this.db, stale), field, TEXT);
      const row = await new Hosting(new ModelStore(this.db, txn)).write(
        {
          field,
          table: "notes",
          rowId: field,
          name: "body",
          kind: TEXT,
          value: note.body,
          ...(note.embedded === undefined ? {} : { entry: note.embedded }),
          written,
        },
        snap,
      );
      if (row !== null) rows += 1;
      else if (note.body !== written)
        this.db.notes.write(txn, field, system<Note>({ ...note, body: written }, field, 0));
    }
    await options.between?.();
    this.db.schedule(txn, "pass", "notes");
    if (!this.db.commit(txn)) this.db.conflict("hosted", this.db.against(txn));
    return rows;
  }

  /** The invariant: no unfolded row or marker is left, and each note's body is its chunks'. */
  async settled(fields: readonly string[]): Promise<{ rows: number; bodies: number }> {
    let bodies = 0;
    for (const field of fields) {
      const txn = this.db.open("query");
      const held = await Field.open(new ModelStore(this.db, txn), field, TEXT);
      const note = this.db.notes.read(txn, field);
      if (held !== undefined && note !== null && (await held.render()) !== note.body) bodies += 1;
    }
    return {
      rows: this.db.tables.chunkRows.now.length,
      bodies,
    };
  }

  body(field: string): string {
    return this.db.notes.now.find((note) => note._id === field)?.body ?? "";
  }
}

/** Each char typed is in the bodies exactly once. */
const exactly = (app: App, devices: readonly Device[], fields: readonly string[]): number => {
  const counts = new Map<string, number>();
  for (const field of fields)
    for (const c of app.body(field)) counts.set(c, (counts.get(c) ?? 0) + 1);
  let wrong = 0;
  for (const device of devices) for (const c of device.typed) if (counts.get(c) !== 1) wrong += 1;
  return wrong;
};

const insertAt =
  (c: string, random: Random) =>
  (text: string): string => {
    const chars = Array.from(text);
    chars.splice(random.below(chars.length + 1), 0, c);
    return chars.join("");
  };

const occ = (app: App): Record<string, number> => Object.fromEntries(app.db.occ);

type Line = Record<string, unknown> & { gate: string; pass: boolean };

/** The owner chain under random interleaving at `writers` writers on `fields` fields. */
const race = async (
  writers: number,
  fields: number,
  pushes: number,
  seed: number,
  predate: bigint,
): Promise<Line> => {
  const app = new App(seed);
  app.predate = predate;
  let stranded = 0;
  const names = Array.from({ length: fields }, (_, at) => `note${at}`);
  for (const name of names) app.note(name, "");
  const devices = Array.from({ length: writers }, (_, at) => new Device(at, app));
  for (let n = 0; n < pushes; n++) {
    const device = app.random.pick(devices);
    const field = app.random.pick(names);
    const c = device.char();
    const ops = await app.edit(device, field, insertAt(c, app.random), device.last);
    const next = (): string | undefined =>
      app.db.ready.length === 0
        ? undefined
        : app.db.ready.splice(app.random.below(app.db.ready.length), 1)[0];
    const overlap = app.random.below(3);
    await app.push(device, field, [{ ops }], {
      between: async () => {
        if (overlap !== 1) return;
        const id = next();
        if (id !== undefined) await app.job(id);
      },
    });
    stranded = Math.max(stranded, app.stranded);
    const jobs = app.random.below(3);
    for (let k = 0; k < jobs; k++) {
      const id = next();
      const inner = next();
      if (id === undefined) break;
      await app.job(id, undefined, async () => {
        if (inner === undefined) return;
        if (overlap === 2) await app.job(inner);
        else app.db.ready.push(inner);
      });
    }
  }
  const ran = await app.drain();
  const left = await app.settled(names);
  const wrong = exactly(app, devices, names);
  const conflicts = occ(app);
  const pushOcc = Object.entries(conflicts)
    .filter(([pair]) => pair.startsWith("push×"))
    .reduce((n, [, k]) => n + k, 0);
  const jobs = app.db.jobs.size;
  const settles = conflicts["settle×settle"] ?? 0;
  const folding = app.db.spent.filter((each) => each.kind === "settle");
  const per = (of: (spent: Spent) => number): number =>
    Math.round((folding.reduce((n, each) => n + of(each.spent), 0) / app.folds) * 100) / 100;
  return {
    gate: "race",
    predate: Number(predate),
    "folds in flight, most": app.flown,
    stranded,
    "read again in the transaction": app.behind,
    writers,
    fields,
    pushes: app.pushes,
    jobs,
    "jobs/push": Math.round((jobs / app.pushes) * 100) / 100,
    folds: app.folds,
    "records a fold": Math.round((app.pushes / app.folds) * 100) / 100,
    "ranges a fold": per((spent) => spent.ranges),
    "documents read a fold": per((spent) => spent.docs),
    "documents written a fold": per((spent) => spent.written),
    idle: app.idle,
    exits: Object.fromEntries(app.exits),
    drained: ran,
    occ: conflicts,
    left,
    wrong,
    pass:
      left.rows === 0 &&
      left.bodies === 0 &&
      wrong === 0 &&
      pushOcc === 0 &&
      stranded === 0 &&
      settles === 0 &&
      app.flown === 1,
  };
};

/** The model's own control: two folds of one field overlapping, with no chain to exit either,
 * must conflict, or the race's 0 says nothing. */
const unchained = async (seed: number): Promise<Line> => {
  const app = new App(seed);
  app.note("c", "ab");
  const device = new Device(0, app);
  await app.push(device, "c", [
    { ops: await app.edit(device, "c", (t) => `${t}${device.char()}`) },
  ]);
  app.db.ready.splice(0);
  await app.fold("x", "c", async () => await app.fold("y", "c"));
  const conflicts = occ(app);
  return {
    gate: "race",
    control: "unchained",
    occ: conflicts,
    pass: (conflicts["settle×settle"] ?? 0) === 1,
  };
};

/** Markers inserted by folds (a counter repeat each, injected) while the writer's pushes forget
 * the ones a stale read showed: no push × settle conflict by pair. */
const markers = async (seed: number): Promise<Line> => {
  const app = new App(seed);
  app.note("m", "ab");
  const device = new Device(0, app);
  let flipped = 0;
  let forgotten = 0;
  for (let n = 0; n < 40; n++) {
    const ops = await app.edit(device, "m", (t) => `${t}${device.char()}`);
    await app.push(device, "m", [{ ops }], { snapshot: app.db.clock });
    await app.drain();
    const repeated = new Records([{ counter: 1_000 + n, ops: rooted(ops) }])
      .encode()
      .slice().buffer;
    const txn = app.db.open("push");
    const wake = app.db.schedule(txn, "wake", "m");
    await new Log(new ModelStore(app.db, txn)).write({
      writer: device.hex,
      rows: [
        {
          field: "m",
          records: repeated,
          last: 1_000 + n,
          wake,
        },
      ],
      forget: [],
    });
    app.db.commit(txn);
    const stale = app.db.open("query");
    const marks = await new Answers(new ModelStore(app.db, stale)).markers(device.hex);
    const next = await app.edit(device, "m", (t) => `${device.char()}${t}`);
    await app.push(device, "m", [{ ops: next }], {
      snapshot: app.db.clock,
      forget: marks.map((mark) => mark._id),
      between: async () => {
        const id = app.db.ready.shift();
        if (id !== undefined) await app.job(id, app.db.clock);
      },
    });
    forgotten += marks.length;
    await app.drain();
    flipped = app.db.tables.chunkMarkers.now.length + forgotten;
  }
  const conflicts = occ(app);
  const pushSettle = (conflicts["push×settle"] ?? 0) + (conflicts["settle×push"] ?? 0);
  const wrong = exactly(app, [device], ["m"]);
  return {
    gate: "markers",
    flipped,
    forgotten,
    held: app.db.tables.chunkMarkers.now.length,
    occ: conflicts,
    wrong,
    pass: pushSettle === 0 && flipped >= 40 && wrong === 0,
  };
};

/** §4.1: a row whose replaced record (its correction deletes another writer's char) flips on the
 * value bound; the records around it stand, and the head holds the char and not the correction. */
const flips = async (seed: number): Promise<Line> => {
  const app = new App(seed);
  app.note("f", "");
  const other = new Device(1, app);
  await app.push(other, "f", [{ ops: await app.edit(other, "f", () => "Z") }]);
  await app.drain();
  const device = new Device(0, app);
  const first = await app.edit(device, "f", (t) => `${t}a`);
  const big = "b".repeat(1_100_000);
  const view = await app.view(device, "f", app.db.clock);
  if (view.field === undefined) throw new EmbeddedInvariantError("gate: an unstarted flips field");
  const second = await app.edit(device, "f", (t) => `${t}${big}`);
  const third = await app.edit(device, "f", (t) => `${t}c`);
  const pushed = await app.push(
    device,
    "f",
    [
      { ops: first },
      { ops: second, handler: (argument) => argument.replace("Z", "Y") },
      { ops: third },
    ],
    { snapshot: app.db.clock },
  );
  const row = app.db.tables.chunkRows.now[0];
  const records = row === undefined ? [] : Records.decode(row.records).records;
  const corrected = records.filter((record) => record.correction !== undefined).length;
  await app.drain();
  const body = app.body("f");
  const marks = app.db.tables.chunkMarkers.now;
  const flipped = marks.flatMap((mark) => mark.flipped);
  return {
    gate: "flips",
    verdicts: pushed.verdicts,
    corrected,
    body: body.length > 16 ? `${body.slice(0, 16)}…(${body.length})` : body,
    flipped,
    pass:
      corrected === 1 &&
      body.includes("Z") &&
      !body.includes("Y") &&
      !body.includes("b") &&
      body.includes("a") &&
      body.includes("c") &&
      flipped.length === 1 &&
      flipped[0]?.code === FLIPS.bound,
  };
};

/** §4.3: a counter repeat (a record minting a key the head holds, round one's W9 shape) injected
 * at the fold flips its record `EMBEDDED_INVARIANT`, ops and all; the check refuses it the same.
 * Every record ends whole in the head or named by a marker; with the flip replaced by a skip, the
 * record's delete lands without its insert and no marker names it. */
const held = async (seed: number, skip: boolean): Promise<Line> => {
  const app = new App(seed);
  app.note("h", "xy");
  const device = new Device(0, app);
  const minted = device.minted;
  const base = app.db.clock;
  const original = await app.edit(device, "h", (t) => `${t}${device.char()}`, base);
  await app.push(device, "h", [{ ops: original }]);
  await app.drain();
  device.minted = minted;
  const repeat = await app.edit(device, "h", (t) => `${t}${device.char()}`, base);
  const strike = await app.edit(device, "h", (t) => t.replace("x", ""));
  const again = [...repeat, ...strike];
  let checked = "";
  {
    const stale = app.db.open("query");
    const note = app.db.notes.read(stale, "h");
    const value = note?.body ?? "";
    const asked = {
      field: "h",
      kind: TEXT,
      writer: device.hex,
      digest: digest(value),
      ops: [Addressed.encode(rooted(again)).slice().buffer],
    };
    const head = await Head.open(
      await new Check(new ModelStore(app.db, stale)).read(asked),
      asked,
      TEXT,
      value,
    );
    const verdict = await head.verdict(8, rooted(again), (argument) => argument);
    checked = verdict.kind === "refused" ? verdict.code : verdict.kind;
  }
  const typed = device.typed[1] ?? "\0";
  if (skip) {
    const control = app.db.open("settle");
    const store = new ModelStore(app.db, control);
    const field = await Field.open(store, "h", TEXT);
    if (field === undefined) throw new EmbeddedInvariantError("gate: an unstarted held field");
    const own = (await store.name("h", device.hex))?.index ?? 0;
    await field.need(rooted(again), own);
    for (const op of again)
      if (op.kind !== "insert" || !(await field.judge(rooted([op]), own)).held) field.step(op, own);
    const body = textual(await field.render());
    const whole = body.includes(typed) && !body.includes("x");
    const untouched = !body.includes(typed) && body.includes("x");
    return {
      gate: "held",
      control: "skip",
      checked,
      body,
      lost: !whole && !untouched,
      pass: whole || untouched,
    };
  }
  const txn = app.db.open("push");
  const wake = app.db.schedule(txn, "wake", "h");
  await new Log(new ModelStore(app.db, txn)).write({
    writer: device.hex,
    rows: [
      {
        field: "h",
        records: new Records([{ counter: 7, ops: rooted(again) }]).encode().slice().buffer,
        last: 7,
        wake,
      },
    ],
    forget: [],
  });
  if (!app.db.commit(txn)) throw new EmbeddedInvariantError("gate: the injected row uncommitted");
  await app.drain();
  const body = app.body("h");
  const flipped = app.db.tables.chunkMarkers.now.flatMap((mark) => mark.flipped);
  const untouched = !body.includes(typed) && body.includes("x");
  const named = flipped.some((each) => each.counter === 7 && each.code === FLIPS.held);
  return {
    gate: "held",
    control: "flip",
    checked,
    body,
    flipped,
    pass: checked === "EMBEDDED_INVARIANT" && named && untouched,
  };
};

/** log.yaml, Behind: a check whose stale snapshot predates its writer's last call reads `S` again
 * in the push's transaction, so a handler writing the whole value meets that call's chars; the
 * red control trusts the snapshot, and the earlier call's char outlives the handler's clear. */
const own = async (seed: number, trusting: boolean): Promise<Line> => {
  const app = new App(seed);
  app.trusting = trusting;
  app.note("o", "ab");
  const device = new Device(0, app);
  const before = app.db.clock;
  await app.push(
    device,
    "o",
    [{ ops: await app.edit(device, "o", (t) => `${t}${device.char()}`) }],
    {
      snapshot: app.db.clock,
    },
  );
  const ops = await app.edit(device, "o", (t) => `${t}${device.char()}`);
  const pushed = await app.push(device, "o", [{ ops, handler: () => "" }], { snapshot: before });
  await app.drain();
  const body = app.body("o");
  return {
    gate: "own",
    ...(trusting ? { control: "trusting" } : {}),
    verdicts: pushed.verdicts,
    "read again in the transaction": app.behind,
    body,
    pass: body === "" && pushed.verdicts[0] === "replaced",
  };
};

/** log.yaml, Behind: a correction past the chunks its check read reads them on a snapshot at the
 * check's control version, or, where that version moved, reads `S` again whole and judges the call
 * again. */
const corrected = async (seed: number, moved: boolean): Promise<Line> => {
  const app = new App(seed);
  app.note("w", "");
  const device = new Device(0, app);
  const other = new Device(1, app);
  const long = "w".repeat(12_000);
  await app.push(device, "w", [{ ops: await app.edit(device, "w", () => long) }], {
    snapshot: app.db.clock,
  });
  await app.drain();
  const at = app.db.clock;
  const chunks = (await app.view(device, "w", at)).field?.router.entries.length ?? 0;
  const ops = await app.edit(device, "w", (t) => `q${t}`);
  let typed = "";
  if (moved) {
    typed = other.char();
    await app.push(other, "w", [{ ops: await app.edit(other, "w", (t) => `${typed}${t}`) }], {
      snapshot: app.db.clock,
    });
    await app.drain();
  }
  const pushed = await app.push(device, "w", [{ ops, handler: (argument) => `${argument}!` }], {
    snapshot: at,
    further: app.db.clock,
  });
  await app.drain();
  const body = app.body("w");
  const want = `${typed}q${long}!`;
  return {
    gate: "corrected",
    moved,
    chunks,
    verdicts: pushed.verdicts,
    "judged again whole": app.unread,
    body: `${body.slice(0, 4)}…${body.slice(-2)}(${body.length})`,
    pass:
      chunks > 2 &&
      body.length === want.length &&
      body.endsWith("!") &&
      body.includes("q") &&
      (typed === "" || body.includes(typed)) &&
      pushed.verdicts[0] === "replaced" &&
      app.unread === (moved ? 1 : 0),
  };
};

/** §2: the outside writes, each adopted where it is read. */
const adopt = async (seed: number): Promise<Line[]> => {
  const out: Line[] = [];
  {
    const app = new App(seed);
    app.note("d", "hello");
    const device = new Device(0, app);
    await app.push(device, "d", [{ ops: await app.edit(device, "d", (t) => `${t}!`) }]);
    await app.drain();
    app.outside("d", (note) => ({ body: `${note.body} world` }));
    const stale = app.db.open("query");
    const answer = await new Answers(new ModelStore(app.db, stale)).chunks(
      "d",
      TEXT,
      app.body("d"),
      undefined,
    );
    const adopted = answer.kind === "started" && answer.adopted;
    const c = device.char();
    const pushed = await app.push(device, "d", [
      { ops: await app.edit(device, "d", (t) => `${c}${t}`) },
    ]);
    await app.drain();
    out.push({
      gate: "adopt",
      case: "dashboard",
      adopted,
      verdicts: pushed.verdicts,
      body: app.body("d"),
      pass:
        adopted &&
        app.body("d") === `${c}hello! world` &&
        pushed.verdicts.every((v) => v === "applied"),
    });
  }
  {
    const app = new App(seed);
    app.note("r", "abc");
    const device = new Device(0, app);
    await app.push(device, "r", [{ ops: await app.edit(device, "r", (t) => `${t}d`) }]);
    await app.drain();
    const old = app.db.notes.now.find((note) => note._id === "r");
    const oldStale = app.db.open("query");
    const control0 = (await new ModelStore(app.db, oldStale).head("r"))?.version;
    const other = new Device(1, app);
    await app.push(other, "r", [{ ops: await app.edit(other, "r", (t) => t.replace("b", "")) }]);
    await app.drain();
    if (old === undefined || control0 === undefined)
      throw new EmbeddedInvariantError("gate: no restore base");
    app.outside("r", () => ({
      body: old.body,
      ...(old.embedded === undefined ? {} : { embedded: old.embedded }),
    }));
    const restored = await app.push(
      device,
      "r",
      [{ ops: await app.edit(device, "r", (t) => t.replace("c", "")) }],
      {
        pair: { control: control0, ...(old.embedded === undefined ? {} : { row: old.embedded }) },
      },
    );
    const fresh = new Device(2, app);
    const current = await app.push(fresh, "r", [
      { ops: await app.edit(fresh, "r", (t) => `${t}e`) },
    ]);
    await app.drain();
    out.push({
      gate: "adopt",
      case: "restore",
      restored: restored.verdicts,
      current: current.verdicts,
      body: app.body("r"),
      pass:
        restored.verdicts.every((v) => v === "EMBEDDED_REJECTED") &&
        current.verdicts.every((v) => v === "applied"),
    });
  }
  {
    const app = new App(seed);
    app.note("g", "abc");
    const device = new Device(0, app);
    await app.push(device, "g", [{ ops: await app.edit(device, "g", (t) => `${t}d`) }]);
    await app.drain();
    app.outside("g", (note) => ({
      embedded: { counter: (note.embedded?.counter ?? 0) + 5, nonce: "forged" },
    }));
    const pushed = await app.push(device, "g", [
      { ops: await app.edit(device, "g", (t) => `${t}e`) },
    ]);
    await app.drain();
    const entry = app.db.notes.now.find((note) => note._id === "g")?.embedded;
    out.push({
      gate: "adopt",
      case: "forged",
      verdicts: pushed.verdicts,
      entry,
      pass:
        pushed.verdicts.every((v) => v === "applied") &&
        entry?.nonce !== "forged" &&
        app.body("g") === "abcde",
    });
  }
  {
    const app = new App(seed);
    app.note("s", "abc");
    const device = new Device(0, app);
    const issued = new Set<string>();
    const snapshots: { ts: bigint }[] = [];
    for (let n = 0; n < 4; n++) {
      await app.push(device, "s", [{ ops: await app.edit(device, "s", (t) => `${t}${n}`) }]);
      await app.drain();
      const entry = app.db.notes.now.find((note) => note._id === "s")?.embedded;
      if (entry !== undefined) issued.add(`${entry.counter}:${entry.nonce}`);
      snapshots.push({ ts: app.db.clock });
    }
    const back = snapshots[1]?.ts ?? 0n;
    for (const table of [...Object.values(app.db.tables), app.db.notes])
      for (const versions of table.versions.values()) {
        let keep = versions.length;
        while (keep > 0 && (versions[keep - 1]?.ts ?? 0n) > back) keep -= 1;
        versions.splice(keep);
      }
    await app.push(device, "s", [{ ops: await app.edit(device, "s", (t) => `${t}x`) }]);
    await app.drain();
    const entry = app.db.notes.now.find((note) => note._id === "s")?.embedded;
    const reissued = entry !== undefined && issued.has(`${entry.counter}:${entry.nonce}`);
    out.push({
      gate: "adopt",
      case: "snapshot",
      entry,
      reissued,
      pass: !reissued && entry !== undefined,
    });
  }
  {
    const app = new App(seed);
    app.note("e", "abc");
    const devices = Array.from({ length: 10 }, (_, at) => new Device(at, app));
    await app.push(devices[0] ?? new Device(0, app), "e", [
      { ops: await app.edit(devices[0] ?? new Device(0, app), "e", (t) => `${t}.`) },
    ]);
    await app.drain();
    let refused = 0;
    for (const device of devices) {
      const rows = 1 + app.random.below(4);
      for (let n = 0; n < rows; n++) {
        const c = device.char();
        const pushed = await app.push(device, "e", [
          { ops: await app.edit(device, "e", insertAt(c, app.random)) },
        ]);
        refused += pushed.verdicts.filter((v) => v !== "applied").length;
        if (n === 0 && device.index === 3) app.outside("e", () => ({ embedded: undefined }));
      }
    }
    await app.drain();
    const wrong = exactly(app, devices, ["e"]);
    out.push({ gate: "adopt", case: "erased", refused, wrong, pass: refused === 0 && wrong === 0 });
  }
  {
    const app = new App(seed);
    app.note("i", "idle");
    const device = new Device(0, app);
    await app.push(device, "i", [{ ops: await app.edit(device, "i", (t) => `${t}!`) }]);
    await app.drain();
    const rows = app.db.tables.chunkRows.now.length;
    const jobs = app.db.jobs.size;
    app.outside("i", (note) => ({ body: `${note.body} edited` }));
    const answers = new Set<string>();
    let adopted = 0;
    for (let holder = 0; holder < 100; holder++) {
      const stale = app.db.open("query");
      const answer = await new Answers(new ModelStore(app.db, stale)).chunks(
        "i",
        TEXT,
        app.body("i"),
        undefined,
      );
      if (answer.kind === "started" && answer.adopted) adopted += 1;
      if (answer.kind === "started")
        answers.add(answer.chunks.map((each) => Array.from(each.chunk).join(",")).join("|"));
    }
    out.push({
      gate: "adopt",
      case: "idle",
      holders: 100,
      rows: app.db.tables.chunkRows.now.length - rows,
      jobs: app.db.jobs.size - jobs,
      adopted,
      distinct: answers.size,
      pass:
        app.db.tables.chunkRows.now.length === rows &&
        app.db.jobs.size === jobs &&
        adopted === 100 &&
        answers.size === 1,
    });
  }
  return out;
};

/** §3: the status query's runs and ranges, a query a (writer, field). */
const status = async (
  fields: number,
  calls: number,
  stall: boolean,
  seed: number,
): Promise<Line> => {
  const app = new App(seed);
  const names = Array.from({ length: fields }, (_, at) => `s${at}`);
  for (const name of names) app.note(name, "");
  const device = new Device(0, app);
  const subscriptions = new Map<string, { txn: Txn; checked: bigint }>();
  let runs = 0;
  let ranges = 0;
  let most = 0;
  let folds = 0;
  let refolded = 0;
  const by = new Map<string, number>();
  const run = async (field: string): Promise<void> => {
    by.set(field, (by.get(field) ?? 0) + 1);
    const txn = app.db.open("query");
    await new Answers(new ModelStore(app.db, txn)).status(device.hex, field);
    runs += 1;
    ranges += txn.spent.ranges;
    most = Math.max(most, txn.spent.ranges);
    subscriptions.set(field, { txn, checked: txn.snapshot });
  };
  const rerun = async (): Promise<void> => {
    for (const [field, held] of subscriptions) {
      const hit = held.txn.reads.some((read) => read(held.checked) !== undefined);
      held.checked = app.db.clock;
      if (hit) await run(field);
    }
  };
  const wedged = names[0];
  for (let call = 0; call < calls; call++) {
    for (const field of names) {
      const c = device.char();
      await app.push(device, field, [{ ops: await app.edit(device, field, (t) => `${t}${c}`) }], {
        snapshot: app.db.clock,
      });
      if (!subscriptions.has(field)) await run(field);
      await rerun();
    }
    const order = [...names].sort(() => app.random.next() - 0.5);
    for (const field of order) {
      if (stall && field === wedged) continue;
      const wakes = app.db.ready.filter((id) => app.db.jobs.get(id)?.field === field);
      for (const id of wakes) {
        app.db.ready.splice(app.db.ready.indexOf(id), 1);
        await app.fold(id, field);
      }
      const before = runs;
      await rerun();
      if (wakes.length > 0) folds += 1;
      refolded += runs - before;
    }
  }
  const wedgedRuns = wedged === undefined ? 0 : (by.get(wedged) ?? 1) - 1;
  return {
    gate: "status",
    fields,
    calls,
    stall,
    runs,
    ranges,
    "ranges/run": most,
    "re-runs a fold": folds === 0 ? 0 : Math.round((refolded / folds) * 100) / 100,
    ...(stall ? { "wedged re-runs": wedgedRuns } : {}),
    pass: most <= 1 && refolded <= folds && (!stall || wedgedRuns === 0),
  };
};

/** §2.6: a page of P rows reads P documents in 1 range, as plain Convex's does; a change reported
 * costs one chunk answer a changed field. */
/** fields/log.yaml, Adopted: the documents a map's render reads of its keys (`Registers.all`) at
 * `keys` keys each written `writes` times, every write known. */
const registers = async (keys: number, writes: number): Promise<Line> => {
  const tables = new Docs();
  const route = { kind: "map", path: [] } as const;
  await tables.run(async ({ db }) => {
    for (let stamp = 0; stamp < writes; stamp++)
      await Registers.store(
        db as never,
        "r",
        Array.from({ length: keys }, (_, at) => ({
          slot: Routes.slot([]),
          route,
          key: `k${at}`,
          stamp,
          writer: "0".repeat(32),
          counter: stamp * keys + at + 1,
          index: 0,
          value: stamp,
        })),
      );
  });
  const before = tables.counted.documents;
  tables.counted.ranges = 0;
  const won = await tables.run(
    async ({ db }) => await Registers.all(db as never, "r", route, [], () => true),
  );
  const read = tables.counted.documents - before;
  const ranges = tables.counted.ranges;
  const wrong = [...won.values()].filter(({ value }) => value !== writes - 1).length;
  return {
    gate: "registers",
    keys,
    "writes a key": writes,
    "documents read": read,
    "documents a key": read / keys,
    "index ranges": ranges,
    "winners wrong": wrong + keys - won.size,
    pass: wrong === 0 && won.size === keys,
  };
};

/** fields/log.yaml, Applied: the documents a push's check reads after `rows` pushes of one device
 * the fold has not folded yet, each its own unfolded row, on an unstarted field and on one a fold
 * started (`started`), and whether the `S` its push opens renders every char the device typed. */
const unfolded = async (rows: number, started: boolean): Promise<Line> => {
  const app = new App(22);
  app.note("u", "");
  const device = new Device(0, app);
  const type = async (): Promise<void> => {
    await app.push(
      device,
      "u",
      [{ ops: await app.edit(device, "u", (t) => `${t}${device.char()}`) }],
      { snapshot: app.db.clock },
    );
  };
  if (started) {
    await type();
    await app.drain();
  }
  for (let at = 0; at < rows; at++) await type();
  const ops = await app.edit(device, "u", (t) => `${t}${device.char()}`);
  const txn = app.db.open("query", app.db.clock);
  const value = app.db.notes.read(txn, "u")?.body ?? "";
  const before = txn.spent.docs;
  const asked = {
    field: "u",
    kind: TEXT,
    writer: device.hex,
    digest: digest(value),
    ops: [Addressed.encode(rooted(ops)).slice().buffer],
  };
  const snap = await new Check(new ModelStore(app.db, txn)).read(asked);
  const docs = txn.spent.docs - before;
  const shown = textual(await rendered(await Head.open(snap, asked, TEXT, value)));
  const wrong = shown === device.typed.slice(0, -1).join("") ? 0 : 1;
  return {
    gate: "unfolded",
    started,
    "own unfolded rows": rows,
    "documents a check reads": docs,
    "S wrong": wrong,
    pass: wrong === 0,
  };
};

/** `records` records of one device typing a char each on note `h`, every one its own record of
 * the field, and the push's `Heads` over them, its check reading `S` on the model. */
const typing = async (
  records: number,
): Promise<{ held: Heads; pushed: Record0[]; typed: string[] }> => {
  const app = new App(21);
  app.note("h", "");
  const device = new Device(0, app);
  const local = await app.view(device, "h", app.db.clock);
  await local.field.all();
  const counter = { next: device.minted };
  const typed: string[] = [];
  const pushed: Record0[] = [];
  for (let at = 0; at < records; at++) {
    typed.push(`${typed[at - 1] ?? ""}${device.char()}`);
    const edits = local.field.diff(typed[at] ?? "", Author.device(local.own), counter);
    await local.field.apply(edits, local.own, await local.field.judge(edits, local.own));
    const ops = flat(Field.spell(edits, local.own));
    pushed.push({
      functionName: "notes:edit",
      args: {},
      counter: at + 1,
      clock: at + 1,
      minted: 0,
      fields: [],
      held: [
        {
          table: "notes",
          rowId: "h",
          name: "body",
          field: "h",
          counter: at + 1,
          rows: [{ address: [], row: new Row(ops).encode(Row.OWN).slice().buffer }],
          pair: {},
        },
      ],
      logicalFingerprint: "",
      mutationTime: 0,
      randomSeed: "",
      inserts: [],
      schedules: [],
      uploads: [],
      files: [],
      revisionCheckpoints: [],
    });
  }
  const ctx = {
    runQuery: async (reference: object, args: { writer: string; fields: { field: string }[] }) => {
      if (!getFunctionName(reference as never).endsWith(":checking"))
        throw new EmbeddedInvariantError(`gate: a query ${getFunctionName(reference as never)}`);
      const txn = app.db.open("query", app.db.clock);
      const fields = [];
      for (const { field } of args.fields) {
        const value = app.db.notes.read(txn, field)?.body ?? "";
        const asked = { field, kind: TEXT, writer: args.writer, digest: digest(value), ops: [] };
        fields.push({ value, snap: await new Check(new ModelStore(app.db, txn)).read(asked) });
      }
      return { fields, at: txn.snapshot, stamp: "" };
    },
  };
  const installation = new Installation({
    component: componentsGeneric().embedded as never,
    schema: defineEmbeddedSchema({ notes: replicatedTable({ body: e.text() }) }),
  });
  const held = new Heads(
    ctx as never,
    installation,
    { writer: device.hex, forget: [], members: [], whole: false },
    [{ field: "h", table: "notes", rowId: "h", name: "body" }],
    pushed.map((record) => record.held ?? []),
  );
  return { held, pushed, typed };
};

/** mutations/replay.yaml, Runs; fields/merge.yaml, Turn: a push call's held field over `records`
 * records of one device typing a char each, formed into runs as the push forms them (every
 * record left prepared, the first `short` run, the rest unrun) over the call's `S` (`Heads`). Counts
 * the ops a record's `S` applies (`Field.apply`), and checks each record's `expected` is the
 * text every record up to it typed. */
const heads = async (records: number, short: number): Promise<Line> => {
  const { held, pushed, typed } = await typing(records);
  const apply = Field.prototype.apply;
  let applied = 0;
  let wrong = 0;
  Field.prototype.apply = async function (this: Field, ...args) {
    applied += 1;
    return await Reflect.apply(apply, this, args);
  };
  let runs = 0;
  try {
    for (let at = 0; at < records;) {
      const expected: Value[] = [];
      for (const record of pushed.slice(at)) {
        const preparing = await held.prepare(record, async () => undefined);
        if (preparing.kind !== "ready") throw new EmbeddedInvariantError("gate: a record refused");
        expected.push(preparing.held[0]?.expected ?? null);
      }
      const ran = Math.min(short, records - at);
      for (const [k, record] of pushed.slice(at, at + ran).entries()) {
        if (textual(expected[k] ?? null) !== typed[at + k]) wrong += 1;
        await held.judge(record, () => undefined);
      }
      held.unrun();
      runs += 1;
      at += ran;
    }
  } finally {
    Field.prototype.apply = apply;
  }
  return {
    gate: "heads",
    records,
    "runs of": short,
    runs,
    "applies a record": Math.round((applied / records) * 100) / 100,
    "expected wrong": wrong,
    pass: wrong === 0,
  };
};

/** mutations/replay.yaml, Runs; fields/log.yaml, Applied: a push call's held field over `records`
 * records of one device typing a char each, `ahead` prepared at a time and the first of them
 * replaced, the handler writing a char past what the record expected (`Heads.judge`): a replaced
 * record with records pending rebuilds `S` from the base the call kept where it held none, never
 * from every record it logged. Counts the ops `S` applies a record, and checks each record reads
 * what the one before it wrote. */
const replaced = async (records: number, ahead: number): Promise<Line> => {
  const { held, pushed } = await typing(records);
  const apply = Field.prototype.apply;
  const moved = Object.getOwnPropertyDescriptor(Field.prototype, "moved");
  const encode = {
    chunk: Chunk.prototype.encode,
    ids: Ids.prototype.encode,
    slots: Slots.prototype.encode,
  };
  let applied = 0;
  let wrong = 0;
  let based = false;
  let encoded = 0;
  let bytes = 0;
  const counted = <T extends object>(on: T, was: (this: T) => Uint8Array): void => {
    Reflect.set(on, "encode", function (this: T) {
      const out = Reflect.apply(was, this, []);
      if (based) {
        encoded += 1;
        bytes += out.length;
      }
      return out;
    });
  };
  counted(Chunk.prototype, encode.chunk);
  counted(Ids.prototype, encode.ids);
  counted(Slots.prototype, encode.slots);
  if (moved?.get !== undefined) {
    const get = moved.get;
    Object.defineProperty(Field.prototype, "moved", {
      ...moved,
      get(this: Field) {
        based = true;
        try {
          return Reflect.apply(get, this, []);
        } finally {
          based = false;
        }
      },
    });
  }
  Field.prototype.apply = async function (this: Field, ...args) {
    applied += 1;
    return await Reflect.apply(apply, this, args);
  };
  try {
    let last: string | undefined;
    for (let at = 0; at < records; at++) {
      let first: Value | undefined;
      let expected: Value | undefined;
      for (const record of pushed.slice(at, at + ahead)) {
        const preparing = await held.prepare(record, async () => undefined);
        if (preparing.kind !== "ready") throw new EmbeddedInvariantError("gate: a record refused");
        if (first === undefined) {
          first = preparing.held[0]?.read ?? null;
          expected = preparing.held[0]?.expected ?? null;
        }
      }
      if (last !== undefined && textual(first ?? null) !== last) wrong += 1;
      const record = pushed[at];
      if (record === undefined) break;
      const wrote = `${textual(expected ?? null)}!`;
      await held.judge(record, () => wrote);
      held.unrun();
      last = wrote;
    }
  } finally {
    Field.prototype.apply = apply;
    if (moved !== undefined) Object.defineProperty(Field.prototype, "moved", moved);
    Chunk.prototype.encode = encode.chunk;
    Ids.prototype.encode = encode.ids;
    Slots.prototype.encode = encode.slots;
  }
  return {
    gate: "replaced",
    records,
    "prepared ahead": ahead,
    "applies a record": Math.round((applied / records) * 100) / 100,
    "documents the base encodes a record": Math.round((encoded / records) * 100) / 100,
    "bytes the base encodes a record": Math.round(bytes / records),
    "read wrong": wrong,
    pass: wrong === 0,
  };
};

const page = async (rows: number, changed: number, seed: number): Promise<Line> => {
  const app = new App(seed);
  const names = Array.from({ length: rows }, (_, at) => `p${String(at).padStart(5, "0")}`);
  for (const name of names) app.note(name, `title ${name}`);
  const read = (): { pairs: Map<string, string>; spent: Spent } => {
    const txn = app.db.open("query");
    const docs = app.db.notes.scan(
      txn,
      () => true,
      (doc) => [doc._id],
    );
    const pairs = new Map<string, string>();
    for (const doc of docs) pairs.set(doc._id, `${doc.embedded?.nonce ?? "-"}:${digest(doc.body)}`);
    return { pairs, spent: txn.spent };
  };
  const before = read();
  for (let n = 0; n < changed; n++)
    app.outside(app.random.pick(names), (note) => ({ body: `${note.body}+` }));
  const after = read();
  let answers = 0;
  let answerDocs = 0;
  for (const [name, pair] of after.pairs) {
    if (before.pairs.get(name) === pair) continue;
    const txn = app.db.open("query");
    await new Answers(new ModelStore(app.db, txn)).chunks(name, TEXT, app.body(name), undefined);
    answers += 1;
    answerDocs += txn.spent.docs;
  }
  return {
    gate: "page",
    rows,
    "page docs": after.spent.docs,
    "page ranges": after.spent.ranges,
    plain: { docs: rows, ranges: 1 },
    changed,
    answers,
    "answer docs": answerDocs,
    pass: after.spent.docs === rows && after.spent.ranges === 1,
  };
};

/** §8: one bad record among `rows` rows of `records` records: failed folds to isolate it, and rows
 * past the cursor meanwhile. */
const halving = async (rows: number, records: number, seed: number): Promise<Line> => {
  const app = new App(seed);
  app.note("x", "");
  const device = new Device(0, app);
  const bad = app.random.below(rows * records);
  let n = 0;
  for (let r = 0; r < rows; r++) {
    const batch: { ops: Op[] }[] = [];
    const stale = await app.view(device, "x", app.db.clock);
    const field = stale.field;
    await field.all();
    for (let k = 0; k < records; k++, n++) {
      const c = n === bad ? POISON : device.char();
      const counter = { next: device.minted };
      const edits = field.diff(
        `${textual(await rendered(stale))}${c}`,
        Author.device(stale.own),
        counter,
      );
      device.minted = counter.next;
      for (const op of flat(edits)) field.step(op, stale.own);
      batch.push({ ops: flat(Field.spell(edits, stale.own)) });
    }
    await app.push(device, "x", batch, { snapshot: app.db.clock });
  }
  app.db.poison = true;
  let peak = 0;
  let ran = 0;
  while (app.db.ready.length > 0 && ran++ < 100_000) {
    peak = Math.max(peak, app.db.tables.chunkRows.now.length);
    const [id] = app.db.ready.splice(0, 1);
    if (id !== undefined) await app.job(id, app.db.clock);
  }
  const flipped = app.db.tables.chunkMarkers.now.flatMap((mark) => mark.flipped);
  const body = app.body("x");
  return {
    gate: "halving",
    rows,
    records: rows * records,
    failed: app.failed,
    folds: app.folds,
    "rows past cursor, most": peak,
    jobs: ran,
    flipped: flipped.length,
    pass:
      flipped.length === 1 &&
      !body.includes(POISON) &&
      Array.from(body).length === rows * records - 1,
  };
};

/** T2's fold at the preview's 10w shape: `writers` writers' rows of one record each, all in one
 * slice, and what that one fold reads and writes, a fold and a record. */
const foldCost = async (writers: number, rows: number, seed: number): Promise<Line> => {
  const app = new App(seed);
  app.note("c", "ab");
  const devices = Array.from({ length: writers }, (_, at) => new Device(at, app));
  for (const device of devices)
    await app.push(device, "c", [{ ops: await app.edit(device, "c", (t) => `${t}.`) }]);
  await app.drain();
  for (let n = 0; n < rows; n++) {
    const device = devices[n % writers];
    if (device === undefined) continue;
    await app.push(
      device,
      "c",
      [{ ops: await app.edit(device, "c", insertAt(device.char(), app.random)) }],
      {
        snapshot: app.db.clock,
      },
    );
  }
  const from = app.db.spent.length;
  const ready = app.db.ready.splice(0);
  const first = ready[0];
  if (first !== undefined) await app.fold(first, "c");
  const spent = app.db.spent.slice(from).find((each) => each.kind === "settle")?.spent;
  return {
    gate: "fold-cost",
    writers,
    rows,
    "ranges a fold": spent?.ranges,
    "documents read a fold": spent?.docs,
    "documents written a fold": spent?.written,
    "ranges a record": spent === undefined ? 0 : Math.round((spent.ranges / rows) * 100) / 100,
    "documents written a record":
      spent === undefined ? 0 : Math.round((spent.written / rows) * 100) / 100,
    pass: spent !== undefined && spent.ranges <= writers + 8 && spent.written <= rows + 8,
  };
};

/** log.yaml, Collected: a deleted note's field holding more rows than one slice reads, each
 * flipped by the link its collecting fold hands. */
const collected = async (rows: number, seed: number): Promise<Line> => {
  const app = new App(seed);
  app.note("k", "ab");
  const device = new Device(0, app);
  await app.push(device, "k", [{ ops: await app.edit(device, "k", (t) => `${t}.`) }]);
  await app.drain();
  for (let n = 0; n < rows; n++)
    await app.push(
      device,
      "k",
      [{ ops: await app.edit(device, "k", (t) => `${t}${device.char()}`) }],
      {
        snapshot: app.db.clock,
      },
    );
  const txn = app.db.open("outside");
  app.db.notes.write(txn, "k", null);
  app.db.commit(txn);
  await app.drain();
  const flipped = app.db.tables.chunkMarkers.now.flatMap((mark) => mark.flipped).length;
  return {
    gate: "collected",
    rows,
    flipped,
    left: app.db.tables.chunkRows.now.length,
    pass: flipped === rows && app.db.tables.chunkRows.now.length === 0,
  };
};

/** log.yaml, Wedged: an outside write whose adoption fails every fold, records or none: the
 * slice narrows to one record, the flip of it fails too, and the field wedges under the code's
 * pair, each later job exiting on it. */
const wedged = async (records: number, seed: number): Promise<Line> => {
  const app = new App(seed);
  app.note("z", "ab");
  const device = new Device(0, app);
  await app.push(device, "z", [{ ops: await app.edit(device, "z", (t) => `${t}.`) }]);
  await app.drain();
  const batch: { ops: Op[] }[] = [];
  for (let n = 0; n < records; n++)
    batch.push({ ops: await app.edit(device, "z", (t) => `${t}${device.char()}`) });
  await app.push(device, "z", batch.slice(0, 1), { snapshot: app.db.clock });
  app.outside("z", (note) => ({ body: `${note.body}${POISON}` }));
  app.db.poison = true;
  let ran = 0;
  while (app.db.ready.length > 0 && ran < 1_000) {
    const [id] = app.db.ready.splice(0, 1);
    if (id !== undefined) await app.job(id, app.db.clock);
    ran += 1;
  }
  const control = app.db.tables.chunkHeads.now.find((doc) => doc.field === "z");
  return {
    gate: "wedged",
    failed: app.failed,
    jobs: ran,
    exits: Object.fromEntries(app.exits),
    wedge: control?.wedge,
    flipped: app.db.tables.chunkMarkers.now.length,
    pass:
      ran < 1_000 &&
      control?.wedge?.digest === app.code.digest &&
      app.exits.get("wedged") === 1 &&
      app.db.tables.chunkMarkers.now.length === 0,
  };
};

/** §8: a hosted run past 1,000 fields, woken through the table pass. */
const hosted = async (fields: number, seed: number): Promise<Line> => {
  const app = new App(seed);
  const names = Array.from({ length: fields }, (_, at) => `t${String(at).padStart(5, "0")}`);
  for (const name of names) app.note(name, "old");
  const device = new Device(0, app);
  for (const name of names)
    await app.push(device, name, [{ ops: await app.edit(device, name, (t) => `${t}.`) }], {
      snapshot: app.db.clock,
    });
  await app.drain();
  const jobs = app.db.jobs.size;
  const values = new Map(names.map((name) => [name, `new ${name}`]));
  const rows = await app.hosted(values);
  const before = app.db.jobs.size;
  await app.drain();
  const passes = [...app.db.jobs.values()].filter((job) => job.kind === "pass").length;
  const wakes = [...app.db.jobs.values()].filter(
    (job, at) => at >= before && job.kind === "wake",
  ).length;
  const left = await app.settled(names);
  const right = names.every((name) => app.body(name) === `new ${name}`);
  return {
    gate: "hosted",
    fields,
    rows,
    "jobs in the run": before - jobs,
    passes,
    wakes,
    "most scheduled a job": app.scheduled,
    occ: occ(app),
    left,
    pass:
      right &&
      left.rows === 0 &&
      before - jobs === 1 &&
      passes === Math.ceil(fields / 800) &&
      app.scheduled <= 801 &&
      app.db.occ.size === 0,
  };
};

/** log.yaml, Behind: a hosted run whose fields' folds commit between its reads and its commit.
 * `S` read stale meets no fold; read in the transaction (the red control, as before) it meets
 * every fold that moved the control. A row read in the transaction meets the fold's write of it
 * either way, as any Convex writer of that document does. */
const hostedFold = async (
  fields: number,
  seed: number,
  options: { within?: boolean; row?: "stale" },
): Promise<Line> => {
  const app = new App(seed);
  const names = Array.from({ length: fields }, (_, at) => `t${at}`);
  for (const name of names) app.note(name, "old");
  const device = new Device(0, app);
  for (const name of names)
    await app.push(device, name, [{ ops: await app.edit(device, name, (t) => `${t}.`) }], {
      snapshot: app.db.clock,
    });
  await app.drain();
  for (const name of names)
    await app.push(
      device,
      name,
      [{ ops: await app.edit(device, name, insertAt(device.char(), app.random)) }],
      { snapshot: app.db.clock },
    );
  const values = new Map(names.map((name) => [name, `new ${name}`]));
  await app.hosted(values, {
    ...options,
    between: async () => {
      const ready = app.db.ready.splice(0);
      for (const id of ready) await app.job(id, app.db.clock);
    },
  });
  for (let round = 0; round < 64 && app.db.ready.length > 0; round++) await app.drain();
  const wrong = exactly(app, [device], names);
  const shaped = names.filter((name) => {
    const body = Array.from(app.body(name))
      .filter((c) => !device.typed.includes(c))
      .join("");
    return body === `new ${name}`;
  }).length;
  const conflicts = occ(app);
  const hostedSettle = conflicts["hosted×settle"] ?? 0;
  return {
    gate: "hosted-fold",
    fields,
    s: options.within === true ? "transaction" : "stale",
    row: options.row ?? "transaction",
    "hosted×settle": hostedSettle,
    occ: conflicts,
    wrong,
    shaped,
    pass: wrong === 0 && shaped === fields && hostedSettle === 0,
  };
};

/** §6: a `notes:edit`-shaped handler patching `updatedAt` against folds of the note, and the plain
 * control, where every keystroke patches the document. */
const updated = async (writers: number, keystrokes: number, seed: number): Promise<Line> => {
  const app = new App(seed);
  app.note("u", "");
  const devices = Array.from({ length: writers }, (_, at) => new Device(at, app));
  let edits = 0;
  for (let n = 0; n < keystrokes; n++) {
    const device = app.random.pick(devices);
    await app.push(device, "u", [
      { ops: await app.edit(device, "u", insertAt(device.char(), app.random)) },
    ]);
    const txn = app.db.open("edit", app.db.clock);
    const note = app.db.notes.read(txn, "u");
    if (app.db.ready.length > 0 && app.random.below(2) === 0) {
      const [id] = app.db.ready.splice(0, 1);
      if (id !== undefined) await app.job(id);
    }
    if (note !== null)
      app.db.notes.write(txn, "u", system<Note>({ ...note, updatedAt: n }, "u", 0));
    if (!app.db.commit(txn)) app.db.conflict("edit", app.db.against(txn));
    edits += 1;
  }
  await app.drain();
  const plain = new App(seed);
  plain.note("u", "");
  let plainOcc = 0;
  for (let n = 0; n < keystrokes; n++) {
    const a = plain.db.open("edit");
    const b = plain.db.open("edit");
    const na = plain.db.notes.read(a, "u");
    const nb = plain.db.notes.read(b, "u");
    if (na !== null)
      plain.db.notes.write(
        a,
        "u",
        system<Note>({ ...na, body: `${na.body}a`, updatedAt: n }, "u", 0),
      );
    if (nb !== null)
      plain.db.notes.write(
        b,
        "u",
        system<Note>({ ...nb, body: `${nb.body}b`, updatedAt: n }, "u", 0),
      );
    plain.db.commit(a);
    if (app.random.below(writers) !== 0 && !plain.db.commit(b)) plainOcc += 1;
  }
  const conflicts = occ(app);
  return {
    gate: "updated",
    writers,
    keystrokes,
    edits,
    folds: app.folds,
    "checks behind": app.behind,
    "edit×settle": conflicts["edit×settle"] ?? 0,
    occ: conflicts,
    "plain control": plainOcc,
    pass: true,
  };
};

/** One kind the `kinds-cost` gate writes: its declared kind, its first value of `n` items, and a
 * device's edit of one item near the middle, which a handler that corrects writes once more. */
interface Costed {
  readonly kind: Declared;
  seed(n: number): Value;
  edit(value: Value, mark: string): Value;
}

const objects = (n: number, from = 0): Value[] =>
  Array.from({ length: n }, (_, k) => ({ v: `item ${from + k}` }));

const midst = <T>(items: readonly T[], item: T): T[] => {
  const mid = Math.floor(items.length / 2);
  return [...items.slice(0, mid), item, ...items.slice(mid)];
};

const arrayed = (value: Value | undefined): Value[] => {
  if (!Array.isArray(value)) throw new EmbeddedInvariantError("gate: a list that is no array");
  return value;
};

const fielded = (value: Value | undefined): Record<string, Value> => {
  if (typeof value !== "object" || value === null || Array.isArray(value))
    throw new EmbeddedInvariantError("gate: a map that is no object");
  return Object.fromEntries(Object.entries(value).filter(([, each]) => each !== undefined));
};

const chars = (n: number): string =>
  Array.from({ length: n }, (_, k) => String.fromCharCode(97 + (k % 26))).join("");

const inserted = (text: string, mark: string): string => {
  const units = Array.from(text);
  return midst(units, mark).join("");
};

const LISTED: Declared = { kind: "list", item: { kind: "map", fields: [] } };

const COSTED: Readonly<Record<string, Costed>> = {
  text: {
    kind: TEXT,
    seed: (n) => chars(10 * n),
    edit: (value, mark) => inserted(textual(value), mark),
  },
  rich: {
    kind: { kind: "rich" },
    seed: (n) => ({ marks: [{ from: 0, key: "b", to: 10, value: true }], text: chars(10 * n) }),
    edit: (value, mark) => {
      const rich = fielded(value);
      return { ...rich, text: inserted(textual(rich.text ?? ""), mark) };
    },
  },
  list: {
    kind: LISTED,
    seed: (n) => objects(n),
    edit: (value, mark) => midst(arrayed(value), { v: mark }),
  },
  tree: {
    kind: { kind: "tree", item: { kind: "map", fields: [] } },
    seed: (n) =>
      Nested.flat(
        Array.from({ length: Math.max(1, Math.floor(n / 10)) }, (_, root) => ({
          v: `root ${root}`,
          children: objects(9, root * 9).map((child) => ({ ...fielded(child), children: [] })),
        })),
      ),
    edit: (value, mark) => {
      const roots = arrayed(Nested.outline(value));
      const mid = Math.floor(roots.length / 2);
      return Nested.flat(
        roots.map((root, at) => {
          if (at !== mid) return root;
          const node = fielded(root);
          return { ...node, children: midst(arrayed(node.children), { v: mark, children: [] }) };
        }),
      );
    },
  },
  set: {
    kind: { kind: "set" },
    seed: (n) => Array.from({ length: n }, (_, k) => `member ${k}`),
    edit: (value, mark) => [...arrayed(value), `member ${mark}`],
  },
  map: {
    kind: {
      kind: "map",
      fields: [
        ["items", LISTED],
        ["tally", { kind: "count" }],
      ],
    },
    seed: (n) => ({ items: objects(n), tally: 0 }),
    edit: (value, mark) => {
      const map = fielded(value);
      const tally = typeof map.tally === "number" ? map.tally : 0;
      return { ...map, items: midst(arrayed(map.items), { v: mark }), tally: tally + 1 };
    },
  },
};

/** Principle 7 for every kind (wkindsinc): a field of `n` items, one push of one record (its
 * check's stale reads and the push's own) and the fold that settles it, each the documents it
 * read; `corrected` runs a handler that writes once more than the record, so the push mints a
 * correction. */
const kindCost = async (
  name: string,
  n: number,
  corrected: boolean,
): Promise<Record<string, number | string>> => {
  const costed = COSTED[name];
  if (costed === undefined) throw new EmbeddedInvariantError(`gate: no kind ${name}`);
  const kind = costed.kind;
  const db = new Db();
  const field = "k";
  const writer = Writer.replica(`kinds cost ${name}`);
  let value: Value = costed.seed(n);
  let entry: Version | undefined;
  let minted = 0;
  let counter = 0;
  const marks = ["Q", "R", "S", "T"];
  const push = async (handler: (argument: Value) => Value) => {
    const asked = { field, kind, writer: writer.hex, digest: digest(value), ops: [] };
    const device = db.open("query");
    const whole = await new Check(new ModelStore(db, device)).read({ ...asked, whole: true });
    const seen = await Head.open(whole, asked, kind, value);
    await seen.field.all();
    const keyed = { next: minted };
    const written = costed.edit(await rendered(seen), marks.shift() ?? "U");
    const edits = Field.spell(seen.field.diff(written, Author.device(seen.own), keyed), seen.own);
    minted = keyed.next;
    const ops = [Addressed.encode(edits).slice().buffer];
    const stale = db.open("query");
    const snap = await new Check(new ModelStore(db, stale)).read({ ...asked, ops });
    const txn = db.open("push");
    const store = new ModelStore(db, txn);
    const head = await Head.open(
      snap,
      { ...asked, ops },
      kind,
      value,
      new FurtherReads(new ModelStore(db, stale)),
    );
    const verdict = await head.verdict(counter, edits, handler);
    if (verdict.kind !== "applied" && verdict.kind !== "replaced")
      throw new EmbeddedInvariantError(`gate: a ${name} record ${verdict.kind}`);
    await new Log(store).write({
      writer: writer.hex,
      rows: [
        {
          field,
          records: new Records([verdict.logged]).encode().slice().buffer,
          last: counter,
          wake: db.schedule(txn, "wake", field),
        },
      ],
      forget: [],
      deployed: head.counter,
    });
    counter += 1;
    if (!db.commit(txn)) throw new EmbeddedInvariantError("gate: a push conflicted");
    return { check: stale.spent.docs, push: txn.spent.docs, verdict: verdict.kind };
  };
  const fold = async () => {
    const txn = db.open("settle");
    const answer = await new Folding(new ModelStore(db, txn)).run({
      field,
      table: "notes",
      rowId: field,
      name: "body",
      kind,
      value,
      rest: 64,
      ...(entry === undefined ? {} : { entry }),
    });
    if (answer.kind !== "folded") throw new EmbeddedInvariantError(`gate: a ${name} fold idle`);
    if (!db.commit(txn)) throw new EmbeddedInvariantError("gate: a fold conflicted");
    value = answer.value;
    entry = answer.version;
    return txn.spent.docs;
  };
  await push((argument) => argument);
  await fold();
  const pushed = await push((argument) =>
    corrected ? costed.edit(argument, marks.shift() ?? "V") : argument,
  );
  const folded = await fold();
  const reread = await new Check(new ModelStore(db, db.open("query"))).read({
    field,
    kind,
    writer: writer.hex,
    digest: "",
    ops: [],
  });
  const settled = await Head.open(
    reread,
    { field, kind, writer: writer.hex, digest: "", ops: [] },
    kind,
    value,
  );
  await settled.field.all();
  const same = Values.equal(await settled.field.render(), value);
  return {
    kind: name,
    n,
    verdict: pushed.verdict,
    "check reads": pushed.check,
    "push reads": pushed.push,
    "fold reads": folded,
    same: same ? "yes" : "no",
  };
};

/** One kind the `last` gate races: its declared kind, its first value, the edit device A makes and
 * the one device B makes of the value both read, and what commit order leaves, B's call
 * committing between A's snapshot and A's commit. */
interface Raced {
  readonly kind: Declared;
  readonly seed: Value;
  a(value: Value): Value;
  b(value: Value): Value;
  last(value: Value): boolean;
}

const node = (v: string, children: Value[] = []): Value => ({ v, children });

const named = (value: Value | undefined, v: string): Record<string, Value> => {
  const found = arrayed(value)
    .map(fielded)
    .find((each) => each.v === v);
  if (found === undefined) throw new EmbeddedInvariantError(`gate: no item ${v}`);
  return found;
};

const RACED: Readonly<Record<string, Raced>> = {
  text: {
    kind: TEXT,
    seed: "abc",
    a: (value) => `${textual(value)}A`,
    b: (value) => `B${textual(value)}`,
    last: (value) => textual(value) === "BabcA",
  },
  rich: {
    kind: { kind: "rich" },
    seed: { marks: [], text: "abcdef" },
    a: (value) => ({ ...fielded(value), marks: [{ from: 0, key: "c", to: 4, value: "A" }] }),
    b: (value) => ({ ...fielded(value), marks: [{ from: 0, key: "c", to: 4, value: "B" }] }),
    last: (value) => {
      const marks = arrayed(fielded(value).marks);
      return marks.length === 1 && fielded(marks[0]).value === "A";
    },
  },
  list: {
    kind: LISTED,
    seed: [{ v: "x" }, { v: "y" }, { v: "z" }, { v: "w" }],
    a: (value) => {
      const [x, ...rest] = arrayed(value);
      return x === undefined ? rest : [...rest, x];
    },
    b: (value) => {
      const [x, y, z, ...rest] = arrayed(value);
      return x === undefined || y === undefined || z === undefined
        ? arrayed(value)
        : [y, z, x, ...rest];
    },
    last: (value) => fielded(arrayed(value)[3]).v === "x",
  },
  tree: {
    kind: { kind: "tree", item: { kind: "map", fields: [] } },
    seed: Nested.flat([node("p", [node("x")]), node("q")]),
    a: (value) => {
      const [p, q] = arrayed(Nested.outline(value)).map(fielded);
      const x = arrayed(p?.children)[0];
      if (p === undefined || q === undefined || x === undefined) return value;
      return Nested.flat([
        { ...p, children: [] },
        { ...q, children: [x] },
      ]);
    },
    b: (value) => {
      const [p, q] = arrayed(Nested.outline(value)).map(fielded);
      const x = arrayed(p?.children)[0];
      if (p === undefined || q === undefined || x === undefined) return value;
      return Nested.flat([{ ...p, children: [] }, q, x]);
    },
    last: (value) => arrayed(named(Nested.outline(value), "q").children).length === 1,
  },
  map: {
    kind: { kind: "map", fields: [["tally", { kind: "count" }]] },
    seed: { k: "seed", tally: 0 },
    a: (value) => ({ ...fielded(value), k: "A" }),
    b: (value) => ({ ...fielded(value), k: "B" }),
    last: (value) => fielded(value).k === "A",
  },
  count: {
    kind: { kind: "count" },
    seed: 0,
    a: (value) => (typeof value === "number" ? value : 0) + 1,
    b: (value) => (typeof value === "number" ? value : 0) + 2,
    last: (value) => value === 3,
  },
};

/** fields/merge.yaml, Last, under fields/log.yaml, Holding: device B's deferred call commits
 * between device A's push's snapshot and its commit, and A's push folds the field in its write.
 * The value once every row settled is what commit order leaves (B's then A's), and A's own row
 * folds in its push: where its ops fold alike in either order (text, a count) beside B's row,
 * and otherwise after it, A's push conflicting with B's commit and running again past it. */
const last = async (name: string): Promise<Line> => {
  const raced = RACED[name];
  if (raced === undefined) throw new EmbeddedInvariantError(`gate: no kind ${name}`);
  const kind = raced.kind;
  const db = new Db();
  const field = "k";
  let value: Value = raced.seed;
  let entry: Version | undefined;
  const asked = (writer: Writer) => ({
    field,
    kind,
    writer: writer.hex,
    digest: digest(value),
    ops: [],
  });
  const fold = async (own?: readonly Id<"chunkRows">[], txn = db.open("settle")) => {
    const answer = await new Folding(new ModelStore(db, txn)).run({
      field,
      table: "notes",
      rowId: field,
      name: "body",
      kind,
      value,
      rest: 64,
      ...(entry === undefined ? {} : { entry }),
      ...(own === undefined ? {} : { own: [...own] }),
    });
    return { answer, txn };
  };
  const settle = async () => {
    for (let round = 0; round < 8; round++) {
      const { answer, txn } = await fold();
      if (!db.commit(txn)) throw new EmbeddedInvariantError("gate: a fold conflicted");
      if (answer.kind !== "folded") return;
      value = answer.value;
      entry = answer.version;
    }
  };
  await settle();
  const authored = async (writer: Writer, edit: (value: Value) => Value) => {
    const whole = await new Check(new ModelStore(db, db.open("query"))).read({
      ...asked(writer),
      whole: true,
    });
    const seen = await Head.open(whole, asked(writer), kind, value);
    await seen.field.all();
    const edits = Field.spell(
      seen.field.diff(edit(await rendered(seen)), Author.device(seen.own), { next: 0 }),
      seen.own,
    );
    return { edits, ops: [Addressed.encode(edits).slice().buffer] };
  };
  const logged = async (
    writer: Writer,
    txn: ReturnType<Db["open"]>,
    edits: Edited[],
    ops: ArrayBuffer[],
  ) => {
    const stale = db.open("query");
    const snap = await new Check(new ModelStore(db, stale)).read({ ...asked(writer), ops });
    const head = await Head.open(
      snap,
      { ...asked(writer), ops },
      kind,
      value,
      new FurtherReads(new ModelStore(db, stale)),
    );
    const verdict = await head.verdict(0, edits, (argument) => argument);
    if (verdict.kind !== "applied")
      throw new EmbeddedInvariantError(`gate: a ${name} record ${verdict.kind}`);
    return await new Log(new ModelStore(db, txn)).write({
      writer: writer.hex,
      rows: [
        {
          field,
          records: new Records([verdict.logged]).encode().slice().buffer,
          last: 0,
          wake: db.schedule(txn, "wake", field),
        },
      ],
      forget: [],
      deployed: head.counter,
    });
  };
  const a = Writer.replica(`last ${name} A`);
  const b = Writer.replica(`last ${name} B`);
  const byA = await authored(a, raced.a);
  const byB = await authored(b, raced.b);
  const holding = async (txn: ReturnType<Db["open"]>) => {
    const ids = await logged(a, txn, byA.edits, byA.ops);
    const held = await fold(ids, txn);
    const store = new ModelStore(db, txn);
    let own = true;
    for (const id of ids) if ((await store.row(id)) !== null) own = false;
    return { held, own, committed: db.commit(txn) };
  };
  const txnA = db.open("push");
  const txnB = db.open("push");
  await logged(b, txnB, byB.edits, byB.ops);
  if (!db.commit(txnB)) throw new EmbeddedInvariantError("gate: B's push conflicted");
  const first = await holding(txnA);
  const pushed = first.committed ? first : await holding(db.open("push"));
  if (!pushed.committed) throw new EmbeddedInvariantError("gate: A's push conflicted again");
  if (pushed.held.answer.kind === "folded") {
    value = pushed.held.answer.value;
    entry = pushed.held.answer.version;
  }
  await settle();
  const commutes = name === "text" || name === "count";
  const ordered = raced.last(value);
  return {
    gate: "last",
    kind: name,
    "own folded in its push": pushed.own,
    "ran again past B": !first.committed,
    "commit order": ordered,
    value,
    pass: ordered && pushed.own && first.committed === commutes,
  };
};

/** Each kind's {@link kindCost} at `n` and `10n`: flat when what it reads at `10n` is at most twice
 * what it reads at `n`, text the control. */
const kindsCost = async (n: number): Promise<Line[]> => {
  const lines: Line[] = [];
  for (const corrected of [false, true])
    for (const name of Object.keys(COSTED)) {
      const small = await kindCost(name, n, corrected);
      const large = await kindCost(name, 10 * n, corrected);
      const counted = ["check reads", "push reads", "fold reads"] as const;
      const grown = counted.filter(
        (key) => Number(large[key]) > 2 * Math.max(1, Number(small[key])),
      );
      lines.push({
        gate: "kinds-cost",
        kind: name,
        handler: corrected ? "corrects" : "as sent",
        n,
        m: 10 * n,
        ...Object.fromEntries(counted.map((key) => [key, [small[key], large[key]]])),
        verdicts: [small.verdict, large.verdict],
        grown,
        pass: grown.length === 0 && small.same === "yes" && large.same === "yes",
      });
    }
  return lines;
};

export class ComponentGate {
  /** Prints one line a gate; false when a gate's verdict failed. */
  static async run(this: void, args: readonly string[]): Promise<boolean> {
    const [which = "all"] = args;
    const lines: Line[] = [];
    const want = (name: string): boolean => which === "all" || which === name;
    if (want("race")) {
      lines.push(await race(4, 2, 400, 1, 0n));
      lines.push(await race(40, 2, 4_000, 2, 0n));
      lines.push(await race(4, 2, 400, 1, 20n));
      lines.push(await race(40, 2, 4_000, 2, 20n));
      lines.push(await unchained(2));
    }
    if (want("own")) {
      lines.push(await own(13, false));
      const control = await own(13, true);
      lines.push({ ...control, pass: !control.pass });
    }
    if (want("corrected")) {
      lines.push(await corrected(14, false));
      lines.push(await corrected(14, true));
    }
    if (want("markers")) lines.push(await markers(3));
    if (want("flips")) lines.push(await flips(4));
    if (want("held")) {
      lines.push(await held(5, false));
      const control = await held(5, true);
      lines.push({ ...control, pass: !control.pass });
    }
    if (want("adopt")) lines.push(...(await adopt(6)));
    if (want("status")) {
      lines.push(await status(3, 3, false, 7));
      lines.push(await status(3_000, 3, false, 7));
      lines.push(await status(3, 20, true, 8));
      lines.push(await status(3, 2_300, true, 8));
    }
    if (want("registers")) {
      lines.push(await registers(20, 1));
      const [small, large] = [await registers(20, 10), await registers(20, 100)];
      const ratio = Number(large["documents a key"]) / Number(small["documents a key"]);
      lines.push(small, { ...large, ratio, pass: large.pass && ratio <= 2 });
    }
    if (want("unfolded"))
      for (const started of [false, true]) {
        const [small, large] = [await unfolded(100, started), await unfolded(1_000, started)];
        const ratio =
          Number(large["documents a check reads"]) / Number(small["documents a check reads"]);
        lines.push(small, { ...large, ratio, pass: large.pass && ratio <= 2 });
      }
    if (want("replaced")) {
      const [small, large] = [await replaced(40, 8), await replaced(400, 8)];
      const ratio = Number(large["applies a record"]) / Number(small["applies a record"]);
      lines.push(small, { ...large, ratio, pass: large.pass && ratio <= 2 });
    }
    if (want("heads")) {
      const [small, large] = [await heads(40, 8), await heads(400, 8)];
      const ratio = Number(large["applies a record"]) / Number(small["applies a record"]);
      lines.push(small, { ...large, ratio, pass: large.pass && ratio <= 2 });
    }
    if (want("page")) lines.push(await page(2_000, 20, 9));
    if (want("halving")) {
      lines.push(await halving(16, 32, 10));
      lines.push(await halving(160, 32, 10));
    }
    if (want("wedged")) lines.push(await wedged(1, 16));
    if (want("collected")) lines.push(await collected(1_100, 17));
    if (want("fold-cost")) {
      lines.push(await foldCost(40, 180, 18));
      lines.push(await foldCost(40, 1_000, 18));
    }
    if (want("hosted")) lines.push(await hosted(1_001, 11));
    if (want("hosted-fold")) {
      lines.push(await hostedFold(20, 15, { row: "stale" }));
      const within = await hostedFold(20, 15, { row: "stale", within: true });
      lines.push({ ...within, control: "within", pass: !within.pass });
      const row = await hostedFold(20, 15, {});
      lines.push({ ...row, control: "row", pass: !row.pass });
    }
    if (want("updated")) lines.push(await updated(4, 400, 12));
    if (want("kinds-cost")) lines.push(...(await kindsCost(400)));
    if (want("last")) for (const name of Object.keys(RACED)) lines.push(await last(name));
    let ok = true;
    for (const line of lines) {
      process.stdout.write(
        `${JSON.stringify(line, (_, value) => (typeof value === "bigint" ? `${value}` : value))}\n`,
      );
      ok &&= line.pass;
    }
    return ok;
  }
}
