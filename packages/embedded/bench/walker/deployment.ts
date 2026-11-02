/**
 * The component in one process, for its counted gates (G5–G13): its tables held in memory with
 * their indexes as `schema.ts` declares them, each call a transaction that counts the documents,
 * bytes and index ranges it reads and the documents it writes, as Convex counts them
 * (`getTransactionMetrics`), and that rolls its writes back when it throws. A call runs the
 * registered function's own handler; a job it schedules is kept for the harness to run. Convex's
 * index order is followed for the values the component keys by: undefined, numbers, booleans,
 * strings, bytes.
 */
import { getFunctionName, type FunctionReference } from "convex/server";
import { CommitTsPlaceholder } from "convex/values";

import { DocumentSize } from "../../src/lib/size";
import { LIMITS } from "../../src/lib/limits";
import schema from "../../src/component/schema";
import * as jobs from "../../src/component/jobs";
import * as sequencer from "../../src/component/sequencer";
import type { Written } from "../../../../docs/spec/mutations/commit/timestamps.yaml";

type Value = unknown;
type Doc = Record<string, Value> & { _id: string; _creationTime: number };

/** What an index range bound holds a commit timestamp placeholder as (`Int64(i64::MAX)`). */
const PENDING = 2n ** 63n - 1n;

/**
 * A value as an index orders it: a commit timestamp placeholder, which a mutation reads back in
 * the documents it wrote, as `PENDING` ({@link Written}).
 */
function settled(value: Value): Value {
  return value instanceof CommitTsPlaceholder ? PENDING : value;
}

/** The rank of a value's type in Convex's index order. */
function rank(value: Value): number {
  if (value === undefined) return 0;
  if (value === null) return 1;
  if (typeof value === "bigint") return 2;
  if (typeof value === "number") return 3;
  if (typeof value === "boolean") return 4;
  if (typeof value === "string") return 5;
  if (value instanceof ArrayBuffer) return 6;
  if (Array.isArray(value)) return 7;
  return 8;
}

function compare(left: Value, right: Value): number {
  const a = settled(left);
  const b = settled(right);
  const kinds = rank(a) - rank(b);
  if (kinds !== 0) return kinds;
  if (typeof a === "number" && typeof b === "number") return a - b;
  if (typeof a === "bigint" && typeof b === "bigint") return a < b ? -1 : a > b ? 1 : 0;
  if (typeof a === "boolean" && typeof b === "boolean") return Number(a) - Number(b);
  if (typeof a === "string" && typeof b === "string") return a < b ? -1 : a > b ? 1 : 0;
  if (a instanceof ArrayBuffer && b instanceof ArrayBuffer) {
    const left = new Uint8Array(a);
    const right = new Uint8Array(b);
    const length = Math.min(left.length, right.length);
    for (let at = 0; at < length; at++)
      if (left[at] !== right[at]) return (left[at] as number) - (right[at] as number);
    return left.length - right.length;
  }
  return 0;
}

/** What a transaction spent. */
export class Spent {
  documentsRead = 0;
  bytesRead = 0;
  databaseQueries = 0;
  documentsWritten = 0;
  bytesWritten = 0;
  /** The largest document written. */
  largest = 0;
  /** Documents and bytes read, by table. */
  readonly tables = new Map<string, { docs: number; bytes: number }>();
  /** Index ranges read, by `table.index`. */
  readonly ranges = new Map<string, number>();

  /** `ctx.meta.getTransactionMetrics()` over what was counted, as Convex answers it. */
  metrics(scheduled: number) {
    return {
      bytesRead: {
        used: this.bytesRead,
        remaining: LIMITS.bytesRead - this.bytesRead,
      },
      bytesWritten: {
        used: this.bytesWritten,
        remaining: LIMITS.bytesWritten - this.bytesWritten,
      },
      databaseQueries: {
        used: this.databaseQueries,
        remaining: LIMITS.indexRanges - this.databaseQueries,
      },
      documentsRead: {
        used: this.documentsRead,
        remaining: LIMITS.documentsRead - this.documentsRead,
      },
      documentsWritten: {
        used: this.documentsWritten,
        remaining: LIMITS.documentsWritten - this.documentsWritten,
      },
      functionsScheduled: {
        used: scheduled,
        remaining: 1000 - scheduled,
      },
      scheduledFunctionArgsBytes: { used: 0, remaining: LIMITS.scheduledArgumentBytes },
      filesWritten: { used: 0, remaining: LIMITS.filesWritten },
      fileWriteBytes: { used: 0, remaining: LIMITS.fileWriteBytes },
      filesRead: { used: 0, remaining: LIMITS.filesRead },
      fileReadBytes: { used: 0, remaining: LIMITS.fileReadBytes },
    };
  }

  add(other: Spent): void {
    for (const [index, count] of other.ranges)
      this.ranges.set(index, (this.ranges.get(index) ?? 0) + count);
    for (const [table, held] of other.tables) {
      const mine = this.tables.get(table) ?? { docs: 0, bytes: 0 };
      mine.docs += held.docs;
      mine.bytes += held.bytes;
      this.tables.set(table, mine);
    }
    this.documentsRead += other.documentsRead;
    this.bytesRead += other.bytesRead;
    this.databaseQueries += other.databaseQueries;
    this.documentsWritten += other.documentsWritten;
    this.bytesWritten += other.bytesWritten;
    this.largest = Math.max(this.largest, other.largest);
  }
}

/** A range an index query reads: equal on a prefix of its fields, bounded on the next. */
class Range {
  readonly equal: Value[] = [];
  low: { value: Value; open: boolean } | undefined;
  high: { value: Value; open: boolean } | undefined;

  eq(_field: string, value: Value): this {
    this.equal.push(value);
    return this;
  }

  gt(_field: string, value: Value): this {
    this.low = { value, open: true };
    return this;
  }

  gte(_field: string, value: Value): this {
    this.low = { value, open: false };
    return this;
  }

  lt(_field: string, value: Value): this {
    this.high = { value, open: true };
    return this;
  }

  lte(_field: string, value: Value): this {
    this.high = { value, open: false };
    return this;
  }

  holds(doc: Doc, fields: readonly string[]): boolean {
    for (const [at, value] of this.equal.entries())
      if (compare(doc[fields[at] as string], value) !== 0) return false;
    const next = doc[fields[this.equal.length] as string];
    if (this.low !== undefined) {
      const order = compare(next, this.low.value);
      if (order < 0 || (order === 0 && this.low.open)) return false;
    }
    if (this.high !== undefined) {
      const order = compare(next, this.high.value);
      if (order > 0 || (order === 0 && this.high.open)) return false;
    }
    return true;
  }
}

/** One table's documents. */
class Table {
  readonly docs = new Map<string, Doc>();
  readonly indexes = new Map<string, readonly string[]>();

  constructor(readonly name: string) {}
}

/** Every table of the component's schema. */
export class Tables {
  readonly tables = new Map<string, Table>();
  #next = 0;
  /** The last transaction's commit timestamp: the snapshot the next one reads. */
  clock = 0n;

  constructor() {
    for (const [name, definition] of Object.entries(schema.tables)) {
      const table = new Table(name);
      for (const index of definition[" indexes"]())
        table.indexes.set(index.indexDescriptor, [...index.fields, "_creationTime", "_id"]);
      this.tables.set(name, table);
    }
  }

  table(name: string): Table {
    const table = this.tables.get(name);
    if (table === undefined) throw new Error(`no table ${name}`);
    return table;
  }

  mint(table: string): { id: string; time: number } {
    this.#next += 1;
    return { id: `${table}|${this.#next}`, time: this.#next };
  }

  /** Documents held, by table. */
  counts(): Record<string, number> {
    const out: Record<string, number> = {};
    for (const [name, table] of this.tables) if (table.docs.size > 0) out[name] = table.docs.size;
    return out;
  }
}

const size = (doc: Doc): number => DocumentSize.measure(doc, 32);

/** One call's view of the tables: what it reads and writes is counted, and undone if it throws. */
export class Txn {
  readonly spent = new Spent();
  readonly #undo: (() => void)[] = [];
  readonly #written = new Set<string>();
  readonly #placeholder = new CommitTsPlaceholder();
  readonly scheduled: { fn: unknown; args: unknown }[] = [];

  constructor(private readonly tables: Tables) {}

  #read(doc: Doc): Doc {
    const bytes = size(doc);
    this.spent.documentsRead += 1;
    this.spent.bytesRead += bytes;
    const table = doc._id.split("|")[0] as string;
    const held = this.spent.tables.get(table) ?? { docs: 0, bytes: 0 };
    held.docs += 1;
    held.bytes += bytes;
    this.spent.tables.set(table, held);
    return { ...doc };
  }

  /** Counts `doc` written, refused as Convex refuses a document past its size. */
  #wrote(doc: Doc): void {
    const bytes = size(doc);
    const refusal = DocumentSize.refusal(bytes);
    if (refusal !== undefined) throw new Error(refusal);
    this.spent.bytesWritten += bytes;
    this.spent.largest = Math.max(this.spent.largest, bytes);
  }

  get db(): object {
    const tables = this.tables;
    return {
      get: async (...ref: [string] | [string, string]) => {
        const id = ref[ref.length - 1] as string;
        this.spent.databaseQueries += 1;
        this.#ranged(`${id.split("|")[0]}.by_id`);
        const doc = tables.table(id.split("|")[0] as string).docs.get(id);
        return doc === undefined ? null : this.#read(doc);
      },
      query: (name: string) => this.#query(name),
      insert: async (name: string, value: Record<string, Value>) => {
        const table = tables.table(name);
        const { id, time } = tables.mint(name);
        const doc: Doc = { ...value, _id: id, _creationTime: time };
        table.docs.set(id, doc);
        this.spent.documentsWritten += 1;
        this.#wrote(doc);
        this.#written.add(id);
        this.#undo.push(() => table.docs.delete(id));
        return id;
      },
      patch: async (
        ...ref: [string, Record<string, Value>] | [string, string, Record<string, Value>]
      ) => {
        const id = ref[ref.length - 2] as string;
        const value = ref[ref.length - 1] as Record<string, Value>;
        const table = tables.table(id.split("|")[0] as string);
        const held = table.docs.get(id);
        if (held === undefined) throw new Error(`patch of no document ${id}`);
        const doc: Doc = { ...held };
        for (const [key, field] of Object.entries(value))
          if (field === undefined) delete doc[key];
          else doc[key] = field;
        table.docs.set(id, doc);
        this.spent.documentsWritten += 1;
        this.#wrote(doc);
        this.#written.add(id);
        this.#undo.push(() => table.docs.set(id, held));
      },
      replace: async (
        ...ref: [string, Record<string, Value>] | [string, string, Record<string, Value>]
      ) => {
        const id = ref[ref.length - 2] as string;
        const value = ref[ref.length - 1] as Record<string, Value>;
        const table = tables.table(id.split("|")[0] as string);
        const held = table.docs.get(id);
        if (held === undefined) throw new Error(`replace of no document ${id}`);
        const doc: Doc = { ...value, _id: id, _creationTime: held._creationTime };
        table.docs.set(id, doc);
        this.spent.documentsWritten += 1;
        this.#wrote(doc);
        this.#written.add(id);
        this.#undo.push(() => table.docs.set(id, held));
      },
      delete: async (...ref: [string] | [string, string]) => {
        const id = ref[ref.length - 1] as string;
        const table = tables.table(id.split("|")[0] as string);
        const held = table.docs.get(id);
        if (held === undefined) throw new Error(`delete of no document ${id}`);
        table.docs.delete(id);
        this.spent.documentsWritten += 1;
        this.#undo.push(() => table.docs.set(id, held));
      },
      system: { get: async () => null },
      vars: { commitTs: this.#placeholder },
      normalizeId: (name: string, id: string) => (id.startsWith(`${name}|`) ? id : null),
    };
  }

  #ranged(index: string): void {
    this.spent.ranges.set(index, (this.spent.ranges.get(index) ?? 0) + 1);
  }

  #query(name: string) {
    const read = (doc: Doc) => this.#read(doc);
    const table = this.tables.table(name);
    let fields: readonly string[] = ["_creationTime", "_id"];
    let range = new Range();
    let descending = false;
    let index = "by_creation_time";
    const run = (): Doc[] => {
      this.spent.databaseQueries += 1;
      this.#ranged(`${name}.${index}`);
      const docs = [...table.docs.values()].filter((doc) => range.holds(doc, fields));
      docs.sort((a, b) => {
        for (const field of fields) {
          const order = compare(a[field], b[field]);
          if (order !== 0) return order;
        }
        return 0;
      });
      if (descending) docs.reverse();
      return docs;
    };
    const query = {
      withIndex(named: string, build?: (q: Range) => Range) {
        const held = table.indexes.get(named);
        if (held === undefined) throw new Error(`no index ${name}.${named}`);
        fields = held;
        index = named;
        range = build === undefined ? new Range() : build(new Range());
        return query;
      },
      order(order: "asc" | "desc") {
        descending = order === "desc";
        return query;
      },
      async first() {
        const doc = run()[0];
        return doc === undefined ? null : read(doc);
      },
      async unique() {
        const docs = run();
        if (docs.length > 1) throw new Error(`a unique read of ${name} found ${docs.length}`);
        const doc = docs[0];
        return doc === undefined ? null : read(doc);
      },
      async take(count: number) {
        return run().slice(0, count).map(read);
      },
      async collect() {
        return run().map(read);
      },
      async *[Symbol.asyncIterator]() {
        for (const doc of run()) yield read(doc);
      },
    };
    return query;
  }

  get ctx(): object {
    return {
      db: this.db,
      meta: {
        // Runs are serial, so each reads the state the last one committed.
        getSnapshotTs: () => this.tables.clock,
        getTransactionMetrics: async () => this.spent.metrics(this.scheduled.length),
      },
      runMutation: async () => undefined,
      // Runs are serial and a nested query runs before its caller writes, so the stale snapshot a
      // query asks for is the state this transaction reads.
      runQuery: async (reference: FunctionReference<"query", "internal">, args: object) => {
        const [module, name] = getFunctionName(reference).split(":");
        const found = module === "sequencer" ? sequencer : module === "jobs" ? jobs : undefined;
        const fn = found === undefined ? undefined : Reflect.get(found, name ?? "");
        if (fn === undefined) throw new Error(`no query ${getFunctionName(reference)}`);
        return (fn as Registered)._handler(this.ctx, args);
      },
      scheduler: {
        runAfter: async (_delay: number, fn: unknown, args: unknown) => {
          this.scheduled.push({ fn, args });
          return `_scheduled_functions|${this.scheduled.length}`;
        },
      },
    };
  }

  /**
   * Commit: the transaction takes the next timestamp, which every commit timestamp placeholder
   * it wrote resolves to, as Convex resolves `db.vars.commitTs` at commit.
   */
  commit(): void {
    if (this.#written.size === 0) return;
    this.tables.clock += 1n;
    const ts = this.tables.clock;
    for (const id of this.#written) {
      const table = this.tables.table(id.split("|")[0] as string);
      const doc = table.docs.get(id);
      if (doc === undefined) continue;
      for (const [key, value] of Object.entries(doc))
        if (value instanceof CommitTsPlaceholder) doc[key] = ts;
    }
  }

  undo(): void {
    for (const step of this.#undo.reverse()) step();
    this.#undo.length = 0;
  }
}

/** A registered function's handler, as Convex's registration keeps it. */
type Registered = { readonly _handler: (ctx: object, args: object) => Promise<unknown> };

/** The component's tables and its calls, each counted. */
export class Deployment {
  readonly tables = new Tables();
  /** Every call's spend, by the name it was called under. */
  readonly spent = new Map<string, Spent[]>();
  /** Jobs calls scheduled and the harness has not run. */
  readonly jobs: { fn: unknown; args: unknown }[] = [];

  /** Run `work` as one transaction under `name`: its ctx's reads and writes are counted. */
  async run<T>(
    name: string,
    work: (ctx: never) => Promise<T>,
  ): Promise<{ result: T; spent: Spent }> {
    const txn = new Txn(this.tables);
    try {
      const result = await work(txn.ctx as never);
      txn.commit();
      this.jobs.push(...txn.scheduled);
      const list = this.spent.get(name) ?? [];
      list.push(txn.spent);
      this.spent.set(name, list);
      return { result, spent: txn.spent };
    } catch (error) {
      txn.undo();
      throw error;
    }
  }

  /** Run `fn`'s handler as one transaction; answers its result and what it spent. */
  async call<T>(name: string, fn: unknown, args: object): Promise<{ result: T; spent: Spent }> {
    const txn = new Txn(this.tables);
    const handler = (fn as Registered)._handler;
    try {
      const result = (await handler(txn.ctx, args)) as T;
      txn.commit();
      this.jobs.push(...txn.scheduled);
      const list = this.spent.get(name) ?? [];
      list.push(txn.spent);
      this.spent.set(name, list);
      return { result, spent: txn.spent };
    } catch (error) {
      txn.undo();
      throw error;
    }
  }
}
