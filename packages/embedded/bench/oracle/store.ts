/**
 * The component's tables as a versioned store: every committed mutation is a version, a query
 * reads any earlier version (Convex's `useStaleSnapshot`), and a mutation reads and writes the
 * latest one through its own overlay, which a throw discards whole. A version's tables are
 * {@link Rows}, persistent, so a commit costs the documents it wrote and a version shares the rest.
 */
import type { PaginationOptions, PaginationResult } from "convex/server";
import { filterBuilderImpl, serializeExpression } from "convex-js/filter";
import { convexToJson } from "convex/values";

import { Value } from "../../src/client/value";
import { Answer } from "../../src/lib/answer";
import { Scan as Scanned } from "../../src/client/scan";
import { Expression } from "../../src/server/expression";
import { commitTsPlaceholder } from "../../src/lib/commit";
import { ApplicationError, EmbeddedInvariantError, errorMessage } from "../../src/lib/error";
import { Limit } from "../../src/lib/limit";
import { LIMITS } from "../../src/lib/limits";
import { DocumentSize } from "../../src/lib/size";
import { TableNumber } from "../../src/lib/table";
import { worded, validateJson, type HostedIds } from "../../src/client/validate";
import { encodeValidator } from "../../src/schema/meta";
import schema from "../../src/component/schema";
import { Refusals } from "./refusals";
import type { Validator } from "./validator";
import { Rows } from "./rows";

export type Doc = Record<string, unknown> & { _id: string; _creationTime: number };
export type Tables = ReadonlyMap<string, Rows<Doc>>;
type Bound = {
  readonly field: string;
  readonly op: "eq" | "gt" | "gte" | "lt" | "lte";
  readonly value: unknown;
  /** convex-js's `convexOrUndefinedToJson` of the operand, taken at the call. */
  readonly json: unknown;
};
/** An index position: each of the index's fields, `undefined` where a document lacks it. */
type Key = readonly unknown[];
/** Where a page cursor stands (Convex's opaque `continueCursor`): before the range, past a row, or
 * past the range. */
type Cursor =
  | { readonly kind: "start" }
  | { readonly kind: "after"; readonly key: Key }
  | { readonly kind: "end" };

/** The root component's path in a table's key: Convex's empty path, then its separator. */
const ROOT = "/";
const COMPONENT: ReadonlySet<string> = new Set(Object.keys(schema.tables));

/** The component's tables by name, each with the validator its schema declares for a document. */
const DECLARED = new Map(
  Object.entries(schema.tables).map(([name, table]) => [name, encodeValidator(table.validator)]),
);

/** `db.vars.commitTs` resolved at commit wherever a document holds it, nested objects and arrays
 * included, as Convex resolves it (docs.convex.dev/database/advanced/commit-timestamp). */
const resolved = (value: unknown, ts: bigint, visits = { values: 0 }): unknown => {
  visits.values += 1;
  if (value === commitTsPlaceholder) return ts;
  if (Array.isArray(value)) {
    const items = value.map((item) => resolved(item, ts, visits));
    return items.every((item, at) => item === value[at]) ? value : items;
  }
  if (typeof value !== "object" || value === null || value instanceof ArrayBuffer) return value;
  const entries = Object.entries(value).map(
    ([key, item]) => [key, resolved(item, ts, visits)] as const,
  );
  return entries.every(([key, item]) => item === Reflect.get(value, key))
    ? value
    : Object.fromEntries(entries);
};

/** Where a read was made: the call stack as it read, formatted only when a conflict names it. */
export interface Site {
  readonly stack?: string;
}

/** What a transaction read, as Convex's read set holds it: a point read by id, or an index range
 * up to where its reader stopped (`until`, the last document it took; none where it read to the
 * range's end, which `to` bounds where a page's end cursor does); with the function that read it
 * and where. */
export type Read = (
  | { readonly table: string; readonly id: string }
  | {
      readonly table: string;
      readonly index: string;
      readonly bounds: readonly Bound[];
      readonly desc: boolean;
      /** The key the scan started past, exclusive: a cursor's. */
      readonly from?: Key;
      /** The key the scan stops at, inclusive: a page's end cursor's, which holds when its row is
       * gone. */
      readonly to?: Key;
      until?: Doc;
    }
) & { readonly by?: string; readonly site?: Site; readonly rewrite?: true };

/** A row's version a commit deleted, or rewrote to `after`: an index whose key fields `after`
 * changes, or every index where it is gone, keeps the old entry ({@link Versions.tombs}). */
export interface Tomb {
  readonly before: Doc;
  readonly after: Doc | undefined;
}

/** A document a transaction wrote: as it stood before (none for an insert) and after (none for a
 * delete), and the function that wrote it. */
export interface Write {
  readonly table: string;
  readonly id: string;
  readonly before: Doc | undefined;
  readonly after: Doc | undefined;
  readonly by?: string;
}

/** A transaction's read that a write committed past its snapshot landed in: Convex's OCC refuses
 * its commit and the mutation runs again (convex-backend `reads.rs`, `writes_overlap_by_index`).
 * `reader` and `writer` are the operations whose transactions met. */
export interface Conflict {
  readonly read: Read;
  readonly write: Write;
  readonly reader: string;
  readonly writer: string;
  /** The reader's transaction rewrote the document read, or began to and rolled back. */
  readonly rewrote: boolean;
  /** The reader's run of its transaction that met it, one a retry. */
  readonly attempt: number;
}

const rank = (value: unknown): number => {
  if (value === undefined) return 0;
  if (value === null) return 1;
  if (value === commitTsPlaceholder) return 9;
  if (typeof value === "bigint") return 2;
  if (typeof value === "number") return 3;
  if (typeof value === "boolean") return 4;
  if (typeof value === "string") return 5;
  if (value instanceof ArrayBuffer) return 6;
  if (Array.isArray(value)) return 7;
  return 8;
};

const order = (a: unknown, b: unknown): number => {
  const [ra, rb] = [rank(a), rank(b)];
  if (ra !== rb) return ra - rb;
  if (typeof a === "bigint" && typeof b === "bigint") return a < b ? -1 : a > b ? 1 : 0;
  if (typeof a === "number" && typeof b === "number") return a - b;
  if (typeof a === "boolean" && typeof b === "boolean") return Number(a) - Number(b);
  if (typeof a === "string" && typeof b === "string") return a < b ? -1 : a > b ? 1 : 0;
  if (a instanceof ArrayBuffer && b instanceof ArrayBuffer) {
    const [x, y] = [new Uint8Array(a), new Uint8Array(b)];
    for (let at = 0; at < Math.min(x.length, y.length); at++)
      if (x[at] !== y[at]) return (x[at] ?? 0) - (y[at] ?? 0);
    return x.length - y.length;
  }
  if (Array.isArray(a) && Array.isArray(b)) {
    for (let at = 0; at < Math.min(a.length, b.length); at++) {
      const each = order(a[at], b[at]);
      if (each !== 0) return each;
    }
    return a.length - b.length;
  }
  return 0;
};

/** Two terms in the order of their UTF-8 bytes (docs/spec/search/rank.yaml, Chosen). */
const bytewise = (a: string, b: string): number => {
  const [x, y] = [new TextEncoder().encode(a), new TextEncoder().encode(b)];
  for (let at = 0; at < Math.min(x.length, y.length); at++)
    if (x[at] !== y[at]) return (x[at] ?? 0) - (y[at] ?? 0);
  return x.length - y.length;
};

/** A `withSearchIndex` scan's search field and its query. */
type Searched = { readonly field: string; readonly query: string };
/** A row a search matched, with its score (docs/spec/search/rank.yaml, Bm25). */
type Scored = { readonly doc: Doc; readonly score: number };

class Scan implements AsyncIterable<Doc> {
  /** convex-js's one use of a query: a table's own is chained and iterated as often as it is asked,
   * and each query chained from it once (`QueryInitializerImpl`, `QueryImpl`). */
  #state: "table" | "query" | "chained" | "begun" | "ended" = "table";
  /** convex-js's `MAX_QUERY_OPERATORS`. */
  static readonly #OPERATORS = 256;
  #index = "by_creation_time";
  #ordered = false;
  #bounds: Bound[] = [];
  #desc = false;
  /** The row a page resumes past (`paginate`). */
  #after: Key | undefined;
  /** The row a reactive page ends at (`paginate`'s end cursor): the scan reads nothing past it. */
  #stop: Key | undefined;
  #search: Searched | undefined;
  /** Each row a search ranked, by id, with its score. */
  readonly #scores = new Map<string, number>();
  /** The scan's `filter` expressions, which test each row after the index range reads it. */
  #tests: Expression[] = [];

  constructor(
    private readonly txn: Txn,
    private readonly table: string,
  ) {}

  /** The query a call chains from this one, which takes no other. */
  #chain(): Scan {
    const next = new Scan(this.txn, this.table);
    if (this.#state === "query") {
      this.#state = "chained";
      next.#bounds = this.#bounds;
      next.#tests = this.#tests;
    } else if (this.#state !== "table")
      throw new ApplicationError(
        "A query can only be chained once and can't be chained after iteration begins.",
      );
    next.#state = "query";
    next.#index = this.#index;
    next.#desc = this.#desc;
    next.#ordered = this.#ordered;
    next.#search = this.#search;
    return next;
  }

  fullTableScan(): Scan {
    return this.#chain();
  }

  withIndex(index: string, range?: (q: unknown) => unknown): Scan {
    const next = this.#chain();
    next.#index = index;
    const bounds = next.#bounds;
    // convex-js `IndexRangeBuilderImpl`: each step consumes its builder and hands on a fresh one,
    // and a step on a consumed one throws.
    type Step = (field: string, value: unknown) => unknown;
    const fresh = () => {
      let used = false;
      const step =
        (op: "eq" | "gt" | "gte" | "lt" | "lte"): Step =>
        (field, value) => {
          if (used)
            throw new ApplicationError(
              "IndexRangeBuilder has already been used! Chain your method calls like `q => q.eq(...).eq(...)`. See https://docs.convex.dev/using/indexes",
            );
          used = true;
          bounds.push(Scan.bound(field, op, value));
          return fresh();
        };
      return {
        eq: step("eq"),
        gt: step("gt"),
        gte: step("gte"),
        lt: step("lt"),
        lte: step("lte"),
        /** convex-js `IndexRangeBuilderImpl`'s record of the range it built. */
        get rangeExpressions() {
          return bounds.map(({ field, op, json }) => ({
            type: `${op.charAt(0).toUpperCase()}${op.slice(1)}`,
            fieldPath: field,
            value: json,
          }));
        },
      };
    };
    const builder = fresh();
    range?.(builder);
    return next;
  }

  /**
   * Convex's `withSearchIndex`, its `eq` filters held as bounds. Its read is the whole table, so
   * every write to the table runs it again (docs/spec/search/consistency.yaml, Watch).
   */
  withSearchIndex(index: string, build: (q: unknown) => unknown): Scan {
    const next = this.#chain();
    next.#index = index;
    const bounds = next.#bounds;
    const filters = {
      eq: (field: string, value: unknown) => (bounds.push(Scan.bound(field, "eq", value)), filters),
      /** convex-js `SearchFilterBuilderImpl`'s record of the search it built. */
      get filters() {
        const search = searched();
        return [
          ...(search === undefined
            ? []
            : [{ type: "Search", fieldPath: search.field, value: search.query }]),
          ...bounds.map(({ field, json }) => ({ type: "Eq", fieldPath: field, value: json })),
        ];
      },
    };
    const searched = (): Searched | undefined => next.#search;
    build({
      search: (field: string, query: string) => ((next.#search = { field, query }), filters),
    });
    return next;
  }

  /** A bound as convex-js's builders take it: its operand copied and encoded at the call. */
  static bound(this: void, field: string, op: Bound["op"], value: unknown): Bound {
    return value === undefined
      ? { field, op, value, json: { $undefined: null } }
      : { field, op, value: Value.check(value), json: Value.convexJson(value) };
  }

  /**
   * The rows `search` matches of `docs`, every row of the table, best first, as Convex ranks them
   * from docs/spec/search/rank.yaml: Terms, Query, Chosen, Match, Bm25 and Order. The model's
   * creation times are distinct, so Order's id tie-break never decides.
   */
  static ranked(
    this: void,
    docs: readonly Doc[],
    search: Searched,
    bounds: readonly Bound[],
  ): Scored[] {
    const tokens = (text: unknown): string[] =>
      typeof text !== "string"
        ? []
        : text
            .split(/[^\p{Alphabetic}\p{N}]/u)
            .filter((token) => token !== "" && new TextEncoder().encode(token).length < 32)
            .map((token) => Array.from(token, (char) => char.toLowerCase()).join(""));
    const asked = tokens(search.query).slice(0, 16);
    const last = asked.at(-1);
    if (last === undefined) return [];
    const held = docs.map((doc) => ({ doc, terms: tokens(Scan.field(doc, search.field)) }));
    const all = [...new Set(held.flatMap(({ terms }) => terms))].sort(bytewise);
    const spelled = [...new Set(asked)].filter((term) => all.includes(term)).sort(bytewise);
    const prefixed = all.filter((term) => term.startsWith(last) && !spelled.includes(term));
    const chosen = [
      ...spelled.map((term) => ({ term, boost: 1 })),
      ...prefixed.map((term) => ({ term, boost: 0.5 })),
    ]
      .slice(0, 64)
      .sort((a, b) => bytewise(a.term, b.term));
    const f = Math.fround;
    const [k1, b] = [f(1.2), f(0.75)];
    const rows = held.length;
    const average = f(f(held.reduce((sum, { terms }) => sum + terms.length, 0)) / f(rows));
    const weights = new Map(
      chosen.map(({ term, boost }) => {
        const df = held.filter(({ terms }) => terms.includes(term)).length;
        const idf = f(Math.log(f(1 + f(f(rows - df + 0.5) / f(df + 0.5)))));
        return [term, f(f(idf * f(1 + k1)) * boost)];
      }),
    );
    const scored: Scored[] = [];
    for (const { doc, terms } of held) {
      if (!Scan.within(doc, bounds)) continue;
      const norm = f(k1 * f(f(1 - b) + f(f(b * Scan.norm(terms.length)) / average)));
      let score = 0;
      for (const [term, weight] of weights) {
        const tf = terms.filter((each) => each === term).length;
        if (tf > 0) score = f(score + f(weight * f(tf / f(tf + norm))));
      }
      if (score > 0) scored.push({ doc, score });
    }
    return scored.sort((a, b) => b.score - a.score || b.doc._creationTime - a.doc._creationTime);
  }

  /** A token count as Tantivy's one-byte field norm rounds it down (exact to 40). */
  static norm(this: void, length: number): number {
    const decode = (id: number): number => {
      if (id < 24) return id;
      const bits = (id - 24) & 7;
      const shift = (id - 24) >> 3;
      return 24 + (shift === 0 ? bits : (bits | 8) << (shift - 1));
    };
    let id = 0;
    while (id < 255 && decode(id + 1) <= length) id++;
    return decode(id);
  }

  /** Where `doc` stands in the scan's order, as a page cursor names it: its index's fields, or a
   * search's score and creation time (docs/spec/search/rank.yaml, Cursor). */
  #key(doc: Doc): Key {
    return this.#search === undefined
      ? this.txn.versions.fields(this.table, this.#index).map((field) => Scan.field(doc, field))
      : [this.#scores.get(doc._id), doc._creationTime];
  }

  /** The dead index entries this range walked: each tomb of the index within its bounds and past
   * its cursor, up to `until`, the last row it returned, or to its end where it read every row. */
  #dead(until: Doc | undefined, after: Key | undefined, stop: Key | undefined): void {
    const tombs = this.txn.versions.tombs?.get(Versions.named(this.table));
    if (tombs === undefined) return;
    const fields = this.txn.versions.fields(this.table, this.#index);
    for (const { before, after: kept } of tombs) {
      if (kept !== undefined && Scan.compare(fields, before, kept, false) === 0) continue;
      if (!Scan.within(before, this.#bounds)) continue;
      if (after !== undefined && !this.#past(before, after)) continue;
      if (stop !== undefined && this.#past(before, stop)) continue;
      if (until !== undefined && Scan.compare(fields, before, until, this.#desc) > 0) continue;
      this.txn.versions.counted.dead += 1;
      const { deadIn } = this.txn.versions;
      const table = Versions.named(this.table);
      deadIn.set(table, (deadIn.get(table) ?? 0) + 1);
    }
  }

  /** Whether `doc` stands past `key` in the scan's order. */
  #past(doc: Doc, key: Key): boolean {
    if (this.#search === undefined)
      return Scan.past(this.txn.versions.fields(this.table, this.#index), doc, key, this.#desc);
    const [score, created] = this.#key(doc);
    return order(key[0], score) > 0 || (order(key[0], score) === 0 && order(key[1], created) > 0);
  }

  order(direction: "asc" | "desc"): Scan {
    const next = this.#chain();
    if (next.#search !== undefined)
      throw new ApplicationError(
        "Search queries must always be in relevance order. Can not set order manually.",
      );
    if (next.#ordered) throw new ApplicationError("Queries may only specify order at most once");
    next.#ordered = true;
    next.#desc = direction === "desc";
    return next;
  }

  /** Convex's `filter`: the expression convex-js's builder built tests each row the index range
   * read, so the read counts every row it takes and a page lists the ones that pass. */
  filter(predicate: (q: typeof filterBuilderImpl) => unknown): Scan {
    const next = this.#chain();
    if (next.#tests.length >= Scan.#OPERATORS)
      throw new ApplicationError(
        `Can't construct query with more than ${Scan.#OPERATORS} operators`,
      );
    const built = serializeExpression(predicate(filterBuilderImpl));
    next.#tests.push(Expression.decode(Value.decodeJson(built)));
    return next;
  }

  #passes(doc: Doc): boolean {
    const row = Value.object(doc);
    try {
      return this.#tests.every((test) => test.passes(row));
    } catch (error) {
      throw new ApplicationError(errorMessage(error));
    }
  }

  [Symbol.asyncIterator](): AsyncIterator<Doc> {
    const scan = this.#begun();
    const rows = scan.#rows();
    return {
      next: async () => await rows.next(),
      return: async () => {
        scan.#state = "ended";
        return await rows.return(undefined);
      },
    };
  }

  /** The query an iteration reads, which begins once (`QueryImpl.startQuery`). */
  #begun(): Scan {
    switch (this.#state) {
      case "table":
        return this.#chain().#begun();
      case "query":
        this.#state = "begun";
        return this;
      case "begun":
        throw new ApplicationError("Iteration can only begin on a query once.");
      case "chained":
        throw new ApplicationError(
          "This query has been chained with another operator and can't be reused.",
        );
      case "ended":
        throw new ApplicationError("This query is closed and can't emit any more values.");
    }
  }

  async *#rows(): AsyncGenerator<Doc> {
    for await (const doc of this.#read()) if (this.#passes(doc)) yield doc;
    this.#state = "ended";
  }

  /** The rows the index range reads, in order, before the scan's filters test them. As Convex's
   * index range finds its next row before it counts a read limit, `scanned` is asked of each row
   * it finds before the row is charged, and the read ends there uncharged; a range that runs out
   * is drained before it counts as read to its end, so a byte limit that cuts it leaves its read
   * ending at its last row. */
  async *#read(scanned?: Scanned<Doc>): AsyncGenerator<Doc> {
    this.txn.versions.counted.ranges += 1;
    this.txn.versions.meter("ranges", 1);
    this.txn.charge("ranged", this.table);
    this.txn.interval(
      `${this.table}\0${this.#index}\0${JSON.stringify(this.#bounds, Scan.keyed)}\0${String(this.#desc)}\0${JSON.stringify(this.#after ?? null, Scan.keyed)}\0${JSON.stringify(this.#search ?? null)}`,
    );
    const search = this.#search;
    if (search === undefined)
      Refusals.range(
        `${Versions.named(this.table)}.${this.#index}`,
        this.txn.versions.fields(this.table, this.#index),
        this.#bounds,
      );
    const read: Read = {
      table: this.table,
      index: search === undefined ? this.#index : "by_creation_time",
      bounds: search === undefined ? [...this.#bounds] : [],
      desc: this.#desc,
      ...(search === undefined && this.#after !== undefined ? { from: this.#after } : {}),
      ...(search === undefined && this.#stop !== undefined ? { to: this.#stop } : {}),
      by: this.txn.versions.by,
      site: this.txn.versions.site(),
    };
    this.txn.reads.push(read);
    const after = this.#after;
    const stop = this.#stop;
    const walked = { looked: 0 };
    let held: Iterable<Doc>;
    if (search === undefined) {
      const fields = this.txn.versions.fields(this.table, this.#index);
      const ordered = this.txn
        .table(this.table)
        .ordered(this.#index, (a, b) => Scan.compare(fields, a, b, false), walked);
      const [below, above] = Scan.ends(fields, this.#bounds);
      const [before, beyond] = this.#desc ? [above, below] : [below, above];
      held = (function* (scan: Scan): IterableIterator<Doc> {
        const skip = (doc: Doc): boolean =>
          before(doc) || (after !== undefined && !scan.#past(doc, after));
        for (const doc of ordered.from(scan.#desc, skip, walked)) {
          if (beyond(doc)) return;
          if (Scan.within(doc, scan.#bounds)) yield doc;
        }
      })(this);
    } else {
      const docs = [...this.txn.table(this.table).values()];
      walked.looked += docs.length;
      const ranked = Scan.ranked(docs, search, this.#bounds);
      for (const { doc, score } of ranked) this.#scores.set(doc._id, score);
      held = ranked
        .map(({ doc }) => doc)
        .filter((doc) => after === undefined || this.#past(doc, after));
    }
    let done = false;
    this.txn.versions.open += 1;
    try {
      for (const doc of held) {
        if (stop !== undefined && this.#past(doc, stop)) break;
        if (scanned?.spent === true) return;
        if (search === undefined) read.until = doc;
        this.txn.versions.meter("read", 1);
        this.txn.versions.counted.read += 1;
        this.txn.used.documentsRead += 1;
        this.txn.charge("read", this.table);
        this.txn.used.bytesRead += DocumentSize.value(doc);
        this.txn.limited();
        yield { ...doc };
      }
      scanned?.drained();
      if (scanned?.cut === true) return;
      done = true;
    } finally {
      this.txn.versions.open -= 1;
      this.txn.versions.counted.examined += walked.looked;
      if (search === undefined) this.#dead(done ? undefined : read.until, after, stop);
      if (done) read.until = undefined;
    }
  }

  /**
   * Whether a document stands below the range `bounds` builds over `fields`, and whether above
   * it, in ascending order: its equalities, then a lower or upper bound on the field after them,
   * as Convex's index range takes them; a bound past that shape tested by {@link within}.
   */
  static ends(
    this: void,
    fields: readonly string[],
    bounds: readonly Bound[],
  ): [(doc: Doc) => boolean, (doc: Doc) => boolean] {
    const [low, high]: [unknown[], unknown[]] = [[], []];
    let [lowStrict, highStrict] = [false, false];
    for (const field of fields) {
      const on = bounds.filter((bound) => bound.field === field);
      const eq = on.find(({ op }) => op === "eq");
      if (eq !== undefined) {
        low.push(eq.value);
        high.push(eq.value);
        continue;
      }
      const lower = on.find(({ op }) => op === "gt" || op === "gte");
      const upper = on.find(({ op }) => op === "lt" || op === "lte");
      if (lower !== undefined) {
        low.push(lower.value);
        lowStrict = lower.op === "gt";
      }
      if (upper !== undefined) {
        high.push(upper.value);
        highStrict = upper.op === "lt";
      }
      break;
    }
    const against = (doc: Doc, key: readonly unknown[]): number => {
      for (const [at, value] of key.entries()) {
        const each = order(Scan.field(doc, fields[at] ?? ""), value);
        if (each !== 0) return each;
      }
      return 0;
    };
    return [
      (doc) => {
        const at = against(doc, low);
        return low.length > 0 && (at < 0 || (at === 0 && lowStrict));
      },
      (doc) => {
        const at = against(doc, high);
        return high.length > 0 && (at > 0 || (at === 0 && highStrict));
      },
    ];
  }

  /** A bound's value as text that tells every two Convex values apart. */
  static keyed(this: void, _key: string, value: unknown): unknown {
    if (typeof value === "bigint") return `${value}n`;
    if (value instanceof ArrayBuffer) return [...new Uint8Array(value)];
    return value;
  }

  /** An index field's value, a dotted path reading a nested field as Convex's index does. */
  static field(this: void, doc: Doc, path: string): unknown {
    return path.split(".").reduce<unknown>((at, key) => Reflect.get(Object(at), key), doc);
  }

  static within(this: void, doc: Doc, bounds: readonly Bound[]): boolean {
    return bounds.every(({ field, op, value }) => {
      const at = order(Scan.field(doc, field), value);
      return op === "eq"
        ? at === 0
        : op === "gt"
          ? at > 0
          : op === "gte"
            ? at >= 0
            : op === "lt"
              ? at < 0
              : at <= 0;
    });
  }

  static compare(this: void, fields: readonly string[], a: Doc, b: Doc, desc: boolean): number {
    for (const field of fields) {
      const at = order(Scan.field(a, field), Scan.field(b, field));
      if (at !== 0) return desc ? -at : at;
    }
    return 0;
  }

  /** Whether `doc` stands past `key` in the scan's order. */
  static past(this: void, fields: readonly string[], doc: Doc, key: Key, desc: boolean): boolean {
    for (const [at, field] of fields.entries()) {
      const each = order(Scan.field(doc, field), key[at]);
      if (each !== 0) return desc ? each < 0 : each > 0;
    }
    return false;
  }

  /** A cursor's text: each key field as `[]` when absent, else `[its Convex JSON]`. */
  static encode(this: void, cursor: Cursor): string {
    return JSON.stringify(
      cursor.kind === "after"
        ? { after: cursor.key.map((field) => (field === undefined ? [] : [Value.json(field)])) }
        : { [cursor.kind]: true },
    );
  }

  static decode(this: void, text: string): Cursor | undefined {
    let parsed: unknown;
    try {
      parsed = JSON.parse(text);
    } catch {
      return undefined;
    }
    if (typeof parsed !== "object" || parsed === null) return undefined;
    if ("start" in parsed) return { kind: "start" };
    if ("end" in parsed) return { kind: "end" };
    if (!("after" in parsed) || !Array.isArray(parsed.after)) return undefined;
    const key: unknown[] = [];
    for (const field of parsed.after) {
      if (!Array.isArray(field)) return undefined;
      key.push(field.length === 0 ? undefined : Value.convex(Value.decodeJson(field[0])));
    }
    return { kind: "after", key };
  }

  /**
   * Convex's `paginate`: `numItems` rows past `cursor`, or, given `endCursor` or a query's journal
   * as a reactive page's rerun is, every row through it, so the page keeps its bounds while rows
   * come and go. A query journals the end its page answered.
   */
  async paginate(options: PaginationOptions): Promise<PaginationResult<Doc>> {
    return await this.#chain().#paginate(options);
  }

  async #paginate(options: PaginationOptions): Promise<PaginationResult<Doc>> {
    // convex-backend `async_syscall.rs`, `query_page`
    try {
      Answer.check(options);
    } catch (error) {
      throw new ApplicationError(errorMessage(error));
    }
    // A cursor left out crosses as none, `undefined` leaving no JSON.
    const given: string | null | undefined = options.cursor;
    const start: Cursor | undefined =
      given === null || given === undefined ? { kind: "start" } : Scan.decode(given);
    const pinned =
      (options.endCursor ?? (this.txn.writable ? undefined : this.txn.prior)) || undefined;
    const end = pinned === undefined ? undefined : Scan.decode(pinned);
    if (start === undefined || (pinned !== undefined && end === undefined))
      throw new ApplicationError("Failed to parse cursor");
    // docs/spec/queries/pagination.yaml, Single: Convex's journal refuses a query's second page.
    if (!this.txn.writable) {
      if (this.txn.paginated)
        throw new Error(
          "This query function ran multiple paginated queries. Convex only supports a single paginated query in each query function.",
        );
      this.txn.paginated = true;
    }
    const answered = await this.#page(start, end, pinned, options);
    if (!this.txn.writable) this.txn.journal = answered.continueCursor;
    return answered;
  }

  async #page(
    start: Cursor,
    end: Cursor | undefined,
    pinned: string | undefined,
    options: PaginationOptions,
  ): Promise<PaginationResult<Doc>> {
    const ended = Scan.encode({ kind: "end" });
    // As Convex's `queryPage`: the middle row splits the page, and its read decides the status.
    const scanned = new Scanned<Doc>(options, pinned !== undefined);
    const split = (page: Doc[]) => ({
      splitCursor:
        scanned.middle === undefined
          ? null
          : Scan.encode({ kind: "after", key: this.#key(scanned.middle) }),
      pageStatus: scanned.status(page.length),
    });
    if (start.kind === "end")
      return { page: [], isDone: true, continueCursor: ended, ...split([]) };
    this.#after = start.kind === "after" ? start.key : undefined;
    // As Convex's `queryPage`: the scan stops at the page's last row and reads nothing past it, so
    // the page's read range ends at its continue cursor.
    this.#stop = end?.kind === "after" ? end.key : undefined;
    const page: Doc[] = [];
    const past = (doc: Doc) => Scan.encode({ kind: "after", key: this.#key(doc) });
    // As Convex's `queryPage`: a read limit ends an unpinned page before its next row, and a page
    // whose range ends first is done; the index range reads a row before its filter tests it, so
    // the middle row and a read limit count the rows read, and `numItems` the rows that passed.
    const rows = this.#read(scanned);
    let last: Doc | undefined;
    try {
      for (;;) {
        const next = await rows.next();
        if (next.done === true) break;
        last = next.value;
        scanned.read(next.value);
        if (!this.#passes(next.value)) continue;
        page.push(next.value);
        if (end === undefined && page.length >= options.numItems)
          return { page, isDone: false, continueCursor: past(next.value), ...split(page) };
      }
    } finally {
      await rows.return(undefined);
    }
    if (scanned.cut && last !== undefined)
      return { page, isDone: false, continueCursor: past(last), ...split(page) };
    if (this.#stop !== undefined && pinned !== undefined)
      return { page, isDone: false, continueCursor: pinned, ...split(page) };
    return { page, isDone: true, continueCursor: pinned ?? ended, ...split(page) };
  }

  async first(): Promise<Doc | null> {
    for await (const doc of this.#chain()) return doc;
    return null;
  }

  async unique(): Promise<Doc | null> {
    const [found, second] = await this.take(2);
    if (found !== undefined && second !== undefined)
      throw new ApplicationError(
        `unique() query returned more than one result from table ${Versions.named(this.table)}:\n [${found._id}, ${second._id}, ...]`,
      );
    return found ?? null;
  }

  async collect(): Promise<Doc[]> {
    const out: Doc[] = [];
    for await (const doc of this) out.push(doc);
    return out;
  }

  async take(n: number): Promise<Doc[]> {
    Refusals.given(n, 1, "n", "take");
    if (!Number.isInteger(n) || n < 0)
      throw new TypeError("Arg 1 `n` to `take` must be a non-negative integer");
    const out: Doc[] = [];
    for await (const doc of this.#chain()) {
      if (out.length >= n) break;
      out.push(doc);
    }
    return out;
  }
}

/** What a transaction spent, as Convex's `getTransactionMetrics` counts it. */
export type Used = Record<
  | "documentsRead"
  | "bytesRead"
  | "databaseQueries"
  | "documentsWritten"
  | "bytesWritten"
  | "functionsScheduled"
  | "scheduledFunctionArgsBytes"
  | "filesWritten"
  | "fileWriteBytes"
  | "filesRead"
  | "fileReadBytes",
  number
>;

/** Documents read and written, by table. */
export type Tabled = {
  read: Record<string, number>;
  written: Record<string, number>;
  /** Index ranges begun, by table. */
  ranged: Record<string, number>;
  /** The distinct documents a committed write wrote, by table. */
  rows?: Record<string, number>;
};

/** The metrics a nested call's `transactionLimits` cap, each at Convex's own limit. */
const CAPS = {
  databaseQueries: LIMITS.indexRanges,
  documentsRead: LIMITS.documentsRead,
  bytesRead: LIMITS.bytesRead,
  documentsWritten: LIMITS.documentsWritten,
  bytesWritten: LIMITS.bytesWritten,
  functionsScheduled: LIMITS.functionsScheduled,
} as const;
type Capped = keyof typeof CAPS;
const CAPPED: readonly Capped[] = [
  "databaseQueries",
  "documentsRead",
  "bytesRead",
  "documentsWritten",
  "bytesWritten",
  "functionsScheduled",
];

/** What a nested call is handed: Convex's `transactionLimits`, of the metrics it caps. */
export type Handed = Partial<Record<Capped, number>>;

/** One transaction: reads at its version, writes into tables it derived from it. */
class Txn {
  #derived = new Map<string, Rows<Doc>>();
  readonly written = new Set<Doc>();
  /** {@link interval} */
  readonly #intervals = new Set<string>();
  readonly reads: Read[] = [];
  readonly writes: Write[] = [];
  /** The documents the transaction read and wrote, by table, as {@link used} counts them. */
  readonly tabled: Tabled = { read: {}, written: {}, ranged: {} };
  /** docs/spec/queries/pagination.yaml, Single */
  paginated = false;
  /** A query's journals, as Convex's (docs/spec/queries/pagination.yaml, Journal): the one its
   * subscription carried in, which pins its page's end, and its own, empty until its `paginate`
   * answers an end. */
  prior: string | undefined;
  journal: string | undefined;
  readonly used: Used = {
    documentsRead: 0,
    bytesRead: 0,
    databaseQueries: 0,
    documentsWritten: 0,
    bytesWritten: 0,
    functionsScheduled: 0,
    scheduledFunctionArgsBytes: 0,
    filesWritten: 0,
    fileWriteBytes: 0,
    filesRead: 0,
    fileReadBytes: 0,
  };

  constructor(
    private readonly base: Tables,
    readonly versions: Versions,
    readonly writable: boolean,
    private readonly version: number,
  ) {
    this.app = this.#refused(this.#view((table) => versions.rooted(table)));
  }

  /** What each nested call running under `transactionLimits` may spend through, by metric: the
   * transaction's spend as it started plus what was handed it, innermost last. */
  readonly #caps: Partial<Record<Capped, number>>[] = [];

  /** The most the transaction may have spent of `metric` where it reads now: Convex's limit, or
   * less where a nested call running under `transactionLimits` caps it. */
  room(metric: Capped): number {
    return Math.min(CAPS[metric], ...this.#caps.flatMap((cap) => cap[metric] ?? []));
  }

  /** `body` as a nested call Convex runs under `handed`: each metric capped at the transaction's
   * spend as it starts plus what `handed` gives it (convex-backend
   * `Transaction::set_transaction_limits`). */
  async bound<T>(handed: Handed, body: () => Promise<T>): Promise<T> {
    const cap: Partial<Record<Capped, number>> = {};
    for (const metric of CAPPED) {
      const given = handed[metric];
      if (given !== undefined) cap[metric] = this.used[metric] + given;
    }
    this.#caps.push(cap);
    try {
      return await body();
    } finally {
      this.#caps.pop();
    }
  }

  /** A document read past `documentsRead` or `bytesRead`, or past the cap of a nested call it runs
   * in, fails with Convex's text, and so does every later one, since the counts never fall
   * (convex-backend `database/src/transaction.rs`, `TransactionReadSize`;
   * docs/spec/runtime/dispatch.yaml, Metered). */
  limited(): void {
    if (this.versions.unlimited) return;
    if (this.used.documentsRead > this.room("documentsRead"))
      throw new Error(Limit.text("documentsRead"));
    if (this.used.bytesRead > this.room("bytesRead")) throw new Error(Limit.text("bytesRead"));
  }

  /** `body` as a nested query, whose `paginate` runs on a journal of its own that joins the
   * caller's only where it returns, a second page refused as it joins: convex-backend merges a
   * nested call's journal into its caller's only on success
   * (`isolate/src/environment/udf/async_syscall.rs`), as the pinned convex-local-backend answers. */
  async journaled<T>(body: () => Promise<T>): Promise<T> {
    const paginated = this.paginated;
    this.paginated = false;
    let answered: T;
    try {
      answered = await body();
    } catch (error) {
      this.paginated = paginated;
      throw error;
    }
    if (paginated && this.paginated)
      throw new Error(
        "This query function ran multiple paginated queries. Convex only supports a single paginated query in each query function.",
      );
    this.paginated ||= paginated;
    return answered;
  }

  /** One index range or point read, as Convex records an interval: past `indexRanges`, or the cap
   * of a nested call it runs in, the read fails with Convex's text, and so does every later one,
   * since the count never falls. A read of an interval the transaction read before, `key` (a range
   * from the same bound in the same order, or the same document), adds none, as Convex counts the
   * intervals of its read set, the overlapping merged (convex-backend `reads.rs`,
   * `record_indexed_directly`); one a nested call read stays read once it rolls back. */
  interval(key: string): void {
    if (this.#intervals.has(key)) return;
    this.#intervals.add(key);
    this.used.databaseQueries += 1;
    if (this.used.databaseQueries > this.room("databaseQueries"))
      throw new Error(Limit.text("databaseQueries"));
  }

  /** The intervals a read of the system document `id` records, as a local Convex backend counts
   * them: its row, and a job's arguments, which a cancel reads none of. */
  static #system(this: void, table: string, id: string): string[] {
    const row = `${table}\0_id\0${id}`;
    return table === "_scheduled_functions" ? [row, `${table}\0args\0${id}`] : [row];
  }

  looked(table: string, id: string): void {
    for (const key of Txn.#system(table, id)) this.interval(key);
  }

  /**
   * A nested call starting, whose module's reused context adds `context` reads at every call,
   * first or later, as Convex applies the reads that built it to the transaction by count
   * (convex-backend `validate_reused_context`, `TransactionReadSet::merge`). A start past
   * {@link room} loses the transaction: Convex fails the nested call before its handler runs and
   * upgrades the deterministic error to a system one no handler can catch (convex-backend
   * `isolate/src/environment/udf/async_syscall.rs` `run_udf`), so the whole mutation fails and its
   * socket closes ({@link Versions.lost}).
   */
  load(context: number): void {
    this.used.databaseQueries += context;
    if (this.used.databaseQueries <= this.room("databaseQueries")) return;
    this.versions.lost = Versions.LOST;
    throw new Error(Limit.text("databaseQueries"));
  }

  /** The modules the transaction's nested calls, its schedules and their callers have loaded
   * ({@link validate}). */
  readonly #loaded = new Set<string>();

  /** The installed components the transaction has called ({@link validate}). */
  readonly #mounted = new Set<string>();

  /** Whether the transaction has made a nested call ({@link SHARED}). */
  #nested = false;

  /** The index ranges every transaction's first nested call reads loading a module, whichever
   * module it loads ({@link validate}). */
  static readonly SHARED = 2;

  /**
   * A nested call from `caller` of `called` validated in its caller's transaction before any
   * limits it is handed apply, as the pinned backend (`tools/backend.ts`) charges it: the
   * transaction's first nested call reads {@link SHARED} index ranges, a call of a module the
   * transaction has not loaded one more, and a later call of a loaded module's function, the same
   * or a sibling, none (docs/spec/runtime/meta.yaml, Nested). The first call of a component installed
   * at `mount` reads one more, its configuration's, measured of an application's own component
   * alone. Past {@link room} the call fails with
   * Convex's text, which its caller catches, the transaction kept: Convex validates before the
   * nested call takes the transaction, and upgrades only the nested run's own errors to system
   * ones (convex-backend `isolate/src/environment/udf/async_syscall.rs`, `run_udf`). A loaded
   * module's own imports read one more each, which no registered name shows.
   */
  validate(caller: string, called: string, mount?: string): void {
    const shared = this.#nested ? 0 : Txn.SHARED;
    this.#nested = true;
    const configured = mount === undefined || this.#mounted.has(mount) ? 0 : 1;
    if (mount !== undefined) this.#mounted.add(mount);
    this.#read(shared + configured + this.#loads(caller, called));
  }

  /** `called`'s module read from `caller` to find it exports no such function (convex-backend
   * `validate_schedule_args`). */
  loads(caller: string, called: string): void {
    this.#read(this.#loads(caller, called));
  }

  /** The index range `called`'s module reads, none once the transaction loaded it. */
  #loads(caller: string, called: string): number {
    this.#loaded.add(Txn.#module(caller));
    const module = Txn.#module(called);
    if (this.#loaded.has(module)) return 0;
    this.#loaded.add(module);
    return 1;
  }

  /** `ranges` more index ranges, held to {@link room} though none is new, as Convex holds them. */
  #read(ranges: number): void {
    this.used.databaseQueries += ranges;
    if (this.used.databaseQueries > this.room("databaseQueries"))
      throw new Error(Limit.text("databaseQueries"));
  }

  static #module(this: void, name: string): string {
    return name.slice(0, name.lastIndexOf(":"));
  }

  table(name: string): Rows<Doc> {
    return this.#derived.get(name) ?? this.base.get(name) ?? new Rows<Doc>();
  }

  #mutable(name: string): Rows<Doc> {
    if (!this.writable) throw new EmbeddedInvariantError(`oracle store: a query wrote ${name}`);
    return this.table(name);
  }

  /** `name` with `id` out of its indexes ({@link Rows.unfiled}), or filed in them again. */
  filed(name: string, id: string, filed: boolean): void {
    const rows = this.table(name);
    this.#derived.set(name, filed ? rows.filed(id) : rows.unfiled(id));
  }

  /** `name` with `id` holding `doc`, or without it. */
  #put(name: string, id: string, doc: Doc | undefined): void {
    const rows = this.#mutable(name);
    this.#derived.set(name, doc === undefined ? rows.without(id) : rows.with(id, doc));
  }

  get tables(): Tables {
    const out = new Map(this.base);
    for (const [name, table] of this.#derived) out.set(name, table);
    return out;
  }

  /** A savepoint, as Convex opens one for a nested call: the returned function drops every write
   * made since, as a nested call that throws drops its own. */
  mark(): () => void {
    const copied = new Map(this.#derived);
    const writes = this.writes.length;
    const written = new Set(this.written);
    const { documentsWritten, bytesWritten } = this.used;
    const tabled = { ...this.tabled.written };
    return () => {
      this.tabled.written = tabled;
      this.#derived = copied;
      this.writes.length = writes;
      for (const doc of this.written) if (!written.has(doc)) this.written.delete(doc);
      this.used.documentsWritten = documentsWritten;
      this.used.bytesWritten = bytesWritten;
    };
  }

  charge(kind: "read" | "written" | "ranged", table: string): void {
    const name = Versions.named(table);
    this.tabled[kind][name] = (this.tabled[kind][name] ?? 0) + 1;
  }

  /** One write of a user table, as Convex counts it: every write, the same document's again too,
   * at its new document's size, counted before it is checked, so a write past `documentsWritten`
   * or `bytesWritten` fails with Convex's text and the count stays past the limit for the
   * transaction's metrics to show; a system table's write counts toward neither (convex-backend
   * `database/src/writes.rs` `Writes::update`). A nested call that rolls back restores both, as
   * its writes go (`Transaction::rollback_subtransaction`). */
  #wrote(table: string, doc: Doc | undefined): void {
    if (table.startsWith("_")) return;
    this.used.documentsWritten += 1;
    this.charge("written", table);
    this.used.bytesWritten += doc === undefined ? 0 : DocumentSize.value(doc);
    if (this.versions.unlimited) return;
    if (this.used.documentsWritten > this.room("documentsWritten"))
      throw new Error(Limit.text("documentsWritten"));
    if (this.used.bytesWritten > this.room("bytesWritten"))
      throw new Error(Limit.text("bytesWritten"));
  }

  /** `called` scheduled from `caller`: its module read as a nested call's is, none where it is
   * loaded, before the job is checked and then counted (convex-backend `udf/src/validation.rs`,
   * `validate_schedule_args`; `model/src/scheduled_jobs/mod.rs`, `check_scheduling_limits`). */
  scheduled(caller: string, called: string): void {
    this.#read(this.#loads(caller, called));
    if (!this.versions.unlimited && this.used.functionsScheduled >= this.room("functionsScheduled"))
      throw new Error(Limit.text("functionsScheduled"));
    this.used.functionsScheduled += 1;
  }

  /** The table an id names: an application table by the number it spells, else its prefix. */
  #owner(id: string): string {
    const number = TableNumber.decode(id);
    const named = number === undefined ? undefined : this.versions.owner(number);
    return named ?? id.split(":")[0] ?? "";
  }

  /** convex-backend `normalize_id`: an id in any spelling it still reads answered in its one
   * canonical spelling (docs/spec/storage/ids.md, Spelled): here its upper-case one, and the
   * sixteen bytes in base64 an id was before it carried its table's number, read as an id of the
   * table asked (`crates/value/src/document_id.rs`). */
  #id(table: string, id: string): string | null {
    this.versions.counted.normalized += 1;
    const number = this.versions.numbered(table);
    if (number !== undefined) {
      if (/^[\w-]{21}[AQgw]$/.test(id))
        return TableNumber.encode(number, Buffer.from(id, "base64url"));
      const canonical = id.toLowerCase();
      return TableNumber.decode(canonical) === number ? canonical : null;
    }
    return id.startsWith(`${table}:`) ? id : null;
  }

  readonly db = {
    query: (table: string) => new Scan(this, table),
    get: async (table: string, id?: string) => {
      this.versions.counted.gets += 1;
      this.versions.meter("gets", 1);
      const name = id === undefined ? this.#owner(table) : table;
      const key = id ?? table;
      if (this.versions.unread?.has(key) === true)
        throw new Error(`a read of ${key} the deployment refused`);
      this.interval(`${name}\0_id\0${key}`);
      this.reads.push({ table: name, id: key, by: this.versions.by, site: this.versions.site() });
      const held = this.table(name).get(key);
      const found =
        held === undefined ? this.versions.outside(name, this.version, key) : { ...held };
      if (found !== undefined && found !== null) {
        this.versions.meter("read", 1);
        this.versions.counted.read += 1;
        this.used.documentsRead += 1;
        this.charge("read", name);
        this.used.bytesRead += DocumentSize.value(found);
        this.limited();
      }
      return found ?? null;
    },
    normalizeId: (table: string, id: string) => this.#id(table, id),
    insert: async (table: string, value: Record<string, unknown>) => {
      const { _creationTime: held } = value;
      const kept = this.versions.unlimited && typeof held === "number";
      const created = kept ? held : this.versions.create();
      const number = this.versions.number(table);
      const bits = new Uint8Array(16);
      new DataView(bits.buffer).setUint32(12, created);
      const _id =
        typeof value._id === "string" && !this.versions.applied(table)
          ? value._id
          : number === undefined
            ? `${table}:${created}`
            : TableNumber.encode(number, bits);
      if (this.versions.applied(table)) Refusals.system(_id, created, value);
      const doc: Doc = { ...value, _id, _creationTime: created };
      this.versions.stored(table, doc);
      this.versions.wrote(table, doc);
      this.#wrote(table, doc);
      this.#put(table, _id, doc);
      this.written.add(doc);
      this.writes.push({ table, id: _id, before: undefined, after: doc, by: this.versions.by });
      if (table.startsWith("_"))
        for (const key of Txn.#system(table, _id)) this.#intervals.add(key);
      return _id;
    },
    patch: async (...args: unknown[]) => {
      const [table, id, value] = this.#args(args);
      const tableOf = this.#mutable(table);
      const held = tableOf.get(id) ?? this.versions.outside(table, this.version, id) ?? undefined;
      if (held === undefined) {
        this.interval(`${table} _id ${id}`);
        throw new ApplicationError(`Update on nonexistent document ID ${id}`);
      }
      this.#rewrites(table, id, held);
      const doc: Doc = { ...held };
      for (const [key, next] of Object.entries(value))
        if (next === undefined) {
          // convex-js `patchValueToJson` checks a removed field's name as any other's.
          convexToJson({ [key]: null });
          Reflect.deleteProperty(doc, key);
        } else doc[key] = next;
      if (this.versions.applied(table)) Refusals.system(id, held._creationTime, doc);
      // convex-backend `database/src/transaction.rs`, `patch_inner`: an equal document is no write.
      if (Value.equal(doc, held)) return;
      const refused = this.versions.validator?.(Versions.named(table), doc);
      // Convex's validator refuses a patch with a plain `Error`.
      if (typeof refused === "string") throw new Error(refused);
      if (refused !== undefined) throw refused;
      this.versions.stored(table, doc);
      this.versions.wrote(table, doc);
      this.#wrote(table, doc);
      this.#put(table, id, doc);
      this.written.add(doc);
      this.writes.push({ table, id, before: held, after: doc, by: this.versions.by });
    },
    replace: async (...args: unknown[]) => {
      const [table, id, value] = this.#args(args);
      const tableOf = this.#mutable(table);
      const held = tableOf.get(id);
      if (held === undefined) {
        this.interval(`${table} _id ${id}`);
        throw new ApplicationError(`Replace on nonexistent document ID ${id}`);
      }
      this.#rewrites(table, id, held);
      if (this.versions.applied(table)) Refusals.system(id, held._creationTime, value);
      const doc: Doc = { ...value, _id: held._id, _creationTime: held._creationTime };
      for (const [key, next] of Object.entries(doc))
        if (next === undefined) Reflect.deleteProperty(doc, key);
      if (Value.equal(doc, held)) return;
      this.versions.stored(table, doc);
      this.versions.wrote(table, doc);
      this.#wrote(table, doc);
      this.#put(table, id, doc);
      this.written.add(doc);
      this.writes.push({ table, id, before: held, after: doc, by: this.versions.by });
    },
    delete: async (...args: unknown[]) => {
      const table = args.length >= 2 ? String(args[0]) : this.#owner(String(args[0]));
      const id = String(args.length >= 2 ? args[1] : args[0]);
      const tableOf = this.#mutable(table);
      const held = tableOf.get(id);
      if (held === undefined && this.versions.applied(table))
        throw new ApplicationError(`Delete on nonexistent document ID ${id}`);
      if (held !== undefined) this.#rewrites(table, id, held);
      this.writes.push({ table, id, before: held, after: undefined, by: this.versions.by });
      this.versions.meter("written", 1);
      this.#wrote(table, undefined);
      this.#put(table, id, undefined);
    },
    system: {
      normalizeId: (table: string, id: string) => this.#id(table, id),
      query: (table: string) => new Scan(this, table),
      get: async (table: string, id?: string) => {
        const name = id === undefined ? this.#owner(table) : table;
        const key = id ?? table;
        this.looked(name, key);
        this.reads.push({ table: name, id: key, by: this.versions.by, site: this.versions.site() });
        return this.table(name).get(key) ?? null;
      },
    },
    vars: { commitTs: commitTsPlaceholder },
  };

  /** {@link db} as the application's functions reach it: its tables are the root component's,
   * which the component's own tables of the same name never meet ({@link Versions.rooted}). */
  readonly app: Txn["db"];

  /** {@link db} as the functions of the component installed at `mount` reach it: its tables are
   * keyed by its path, as Convex keys a component's tables, so no other component's meet them. */
  mounted(mount: string): Txn["db"] {
    return this.#view((table) => `${mount}/${table}`);
  }

  /** The application's `db` refusing the calls Convex refuses, where the application's tables have
   * their numbers: a harness's own application, which numbers none, names its rows by table. */
  #refused(db: Txn["db"]): Txn["db"] {
    const { refusals } = this.versions;
    if (refusals === undefined) return db;
    const row = (args: readonly unknown[]): [string | undefined, unknown, unknown] =>
      args[2] === undefined ? [undefined, args[0], args[1]] : [String(args[0]), args[1], args[2]];
    const rewrite =
      (method: "patch" | "replace") =>
      async (...args: unknown[]): Promise<void> => {
        const [table, id, value] = row(args);
        Refusals.given(id, 1, "id", method);
        Refusals.given(value, 2, "value", method);
        refusals.written(`db.${method}`, table, id);
        Refusals.value(`db.${method}`, value);
        await db[method](...(table === undefined ? [id, value] : [table, id, value]));
      };
    const side = (system: boolean) => ({
      query: (table: string) => {
        Refusals.sided(table, system, "query");
        return (system ? db.system : db).query(table);
      },
      normalizeId: (table: string, id: string) => {
        Refusals.given(table, 1, "tableName", "normalizeId");
        Refusals.given(id, 2, "id", "normalizeId");
        Refusals.sided(table, system, "normalizeId");
        return (system ? db.system : db).normalizeId(table, id);
      },
      get: async (first: string, second?: string) => {
        const [table, id] = second === undefined ? [undefined, first] : [first, second];
        refusals.read(table, id, system);
        const { get } = system ? db.system : db;
        return table === undefined ? await get(id) : await get(table, id);
      },
    });
    return {
      ...db,
      ...side(false),
      system: side(true),
      insert: async (table: string, value: Record<string, unknown>) => {
        if (table.startsWith("_"))
          throw new ApplicationError("System tables (prefixed with `_`) are read-only.");
        Refusals.given(value, 2, "value", "insert");
        Refusals.value("db.insert", value);
        return await db.insert(table, value);
      },
      patch: rewrite("patch"),
      replace: rewrite("replace"),
      delete: async (first: unknown, second?: unknown) => {
        const [table, id] = second === undefined ? [undefined, first] : [String(first), second];
        Refusals.given(id, 1, "id", "delete");
        refusals.written("db.delete", table, id);
        await db.delete(...(table === undefined ? [id] : [table, id]));
      },
    };
  }

  /** {@link db} with every table it names keyed by `scoped`. */
  #view(scoped: (table: string) => string): Txn["db"] {
    const named = (args: readonly unknown[], count: number): unknown[] =>
      args.length >= count ? [scoped(String(args[0])), ...args.slice(1)] : [...args];
    return {
      ...this.db,
      query: (table: string) => this.db.query(scoped(table)),
      get: async (table: string, id?: string) =>
        id === undefined ? await this.db.get(table) : await this.db.get(scoped(table), id),
      normalizeId: (table: string, id: string) => this.db.normalizeId(scoped(table), id),
      insert: async (table: string, value: Record<string, unknown>) =>
        await this.db.insert(scoped(table), value),
      patch: async (...args: unknown[]) => await this.db.patch(...named(args, 3)),
      replace: async (...args: unknown[]) => await this.db.replace(...named(args, 3)),
      delete: async (...args: unknown[]) => await this.db.delete(...named(args, 2)),
    };
  }

  /** A patch, replace or delete's read of the row `id` it rewrites, `held`: its `_id` interval and
   * the document whole, as a `get` reads them (convex-backend `database/src/transaction.rs`,
   * `patch_inner`, `replace_inner` and `delete_inner` each `get_inner`). A patch or replace leaving
   * the document as `held` is, then writes nothing, as theirs returns. */
  #rewrites(table: string, id: string, held: Doc): void {
    this.interval(`${table}\0_id\0${id}`);
    this.reads.push({ table, id, by: this.versions.by, site: this.versions.site(), rewrite: true });
    this.used.documentsRead += 1;
    this.charge("read", table);
    this.used.bytesRead += DocumentSize.value(held);
    this.limited();
  }

  /** A `patch` or `replace`'s arguments, with the table named or not, as Convex takes them. */
  #args(args: readonly unknown[]): [string, string, Record<string, unknown>] {
    const named = args.length >= 3;
    const id = String(named ? args[1] : args[0]);
    const value: unknown = named ? args[2] : args[1];
    if (typeof value !== "object" || value === null)
      throw new EmbeddedInvariantError("oracle store: a write of no value");
    return [
      named ? String(args[0]) : this.#owner(id),
      id,
      Object.fromEntries(Object.entries(value)),
    ];
  }
}

export interface Ctx {
  /** The version the transaction reads, which a stale query reads no later than. */
  readonly version: number;
  readonly db: Txn["db"];
  /** {@link Txn.app} */
  readonly app: Txn["db"];
  /** {@link Txn.mounted} */
  readonly mounted: (mount: string) => Txn["db"];
  readonly meta: unknown;
  readonly runQuery: (reference: unknown, args: { writers: string[] }) => Promise<number[]>;
  /** {@link Txn.mark} */
  readonly mark: () => () => void;
  /** {@link Txn.scheduled} */
  readonly scheduled: (caller: string, called: string) => void;
  /** {@link Txn.load} */
  readonly load: (context: number) => void;
  /** {@link Txn.interval} */
  readonly interval: (key: string) => void;
  /** {@link Txn.loads} */
  readonly loads: (caller: string, called: string) => void;
  /** {@link Txn.validate} */
  readonly validate: (caller: string, called: string, mount?: string) => void;
  /** {@link Txn.bound} */
  readonly bound: <T>(handed: Handed, body: () => Promise<T>) => Promise<T>;
  /** {@link Txn.journaled} */
  readonly journaled: <T>(body: () => Promise<T>) => Promise<T>;
  /** What the transaction spent so far. */
  readonly used: Used;
}

/** Every committed version of the component's tables, oldest first; a table outside them (the
 * application's), `outside` answers a row of by its id at a version until a transaction writes it,
 * which every later version then holds. An insert naming its `_id` takes it, as a row a record
 * inserts takes the hosted id its device minted, and one past the write limits keeps its
 * `_creationTime` too, as an import's does. */
export class Versions implements HostedIds {
  readonly #versions: Tables[] = [new Map()];
  /** What each version's commit wrote, by the version's index. */
  readonly #writes: (readonly Write[])[] = [[]];
  /** The operation each version's commit ran, by the version's index. */
  readonly #ops: string[] = [""];
  /** The operation the next {@link write} runs, which a conflict names. */
  op = "";
  #attempts = 0;
  /** The functions running, outermost first, which a read and a write name. */
  readonly calling: string[] = [];
  /** Every conflict a {@link write} at an older snapshot met, oldest first. */
  readonly conflicts: Conflict[] = [];
  /** Every transaction's index ranges and point reads, as Convex counts `databaseQueries` and the
   * documents a `get` reads, the documents they read, and the documents the ranges looked at to
   * find them (docs/spec/principles.yaml, Cost). */
  readonly counted = {
    ranges: 0,
    gets: 0,
    read: 0,
    examined: 0,
    sited: 0,
    dead: 0,
    normalized: 0,
  };
  /** Where set, each commit's deleted rows and moved index keys, as the index entries Convex keeps
   * until its retention prunes them, which a later range walks past and {@link counted} `dead`
   * counts: every one stands for the bench's whole run, which retention's minutes outlast. */
  tombs: Map<string, Tomb[]> | undefined;
  /** {@link counted} `dead`, by the table whose index kept the entries. */
  readonly deadIn = new Map<string, number>();
  /** The index ranges begun and not ended, by their reader reaching the end or returning them. */
  open = 0;
  /** The values commits looked at to resolve `db.vars.commitTs` in what they wrote. */
  readonly stamping = { values: 0 };
  /** The short code of the error that lost the running or last mutation's transaction, as
   * Convex's close frame names it; none while no nested call lost it ({@link Txn.load}). */
  lost: string | undefined;
  /** Where set, a write past Convex's documents or bytes written stands, and the metrics leave
   * their room unbounded: a bench's preparation, which a device would make over several pushes,
   * never what it measures. */
  unlimited = false;
  static readonly LOST = "TooManyReads";
  /** Where set, the application's schema as a patch meets it: Convex's words refusing `doc`, which
   * the patch throws, or none; or a fault the patch throws as it is. */
  validator: ((table: string, doc: Doc) => string | Error | undefined) | undefined;
  /** Where set, the ids whose point read throws, as a read the deployment refuses. */
  unread: ReadonlySet<string> | undefined;
  /** What the last committed write spent. */
  spent: Readonly<Used> | undefined;
  /** What the last committed write read and wrote, by table. */
  tabled: Tabled = { read: {}, written: {}, ranged: {} };
  footprint: { readonly reads: readonly Read[]; readonly writes: readonly Write[] } = {
    reads: [],
    writes: [],
  };
  /** What the last query read, as a subscription's read set holds it. */
  queried: readonly Read[] = [];

  /** What the deployment's mutations spent (`growth.ts`): every count of {@link counted}, and the
   * documents they read and wrote, and the bytes written, outside any
   * read {@link paused}. */
  readonly metered = {
    ranges: 0,
    gets: 0,
    read: 0,
    written: 0,
    bytes: 0,
    calls: 0,
    wire: 0,
  };
  #writing = 0;
  /** Reads the harness makes inside a mutation to check it, which no counter takes. */
  paused = 0;

  /**
   * @param numbers each application table's number, which its inserts' ids spell as Convex's do
   * @param indexes each application table's indexes, by name, with the fields each orders by
   * @param mounted each installed component's tables' indexes, keyed by its mount ({@link Txn.mounted})
   * @param documents each application table's validator, which Convex holds its documents to
   */
  constructor(
    readonly outside: (table: string, version: number, id: string) => Doc | null | undefined = () =>
      undefined,
    numbers: ReadonlyMap<string, number> = new Map(),
    indexes: ReadonlyMap<string, ReadonlyMap<string, string[]>> = new Map(),
    mounted: ReadonlyMap<string, ReadonlyMap<string, string[]>> = new Map(),
    documents: (owner: Refusals["owner"]) => ReadonlyMap<string, Validator> = () => new Map(),
  ) {
    this.#named = new Set(numbers.keys());
    // Convex's file and job tables, system tables numbered as an application's table is.
    this.#file("_storage", Versions.STORAGE);
    this.#file("_scheduled_functions", Versions.SCHEDULED);
    for (const [table, number] of numbers) this.#file(ROOT + table, number);
    this.refusals =
      numbers.size === 0
        ? undefined
        : new Refusals((number) => {
            const key = this.owner(number);
            return key === undefined ? undefined : Versions.named(key);
          });
    this.#documents = documents(this.refusals?.owner ?? (() => undefined));
    this.indexes = new Map([
      ...[...indexes].map(([table, held]) => [ROOT + table, held] as const),
      ...mounted,
    ]);
  }

  /** The tables the application's schema names, none for a harness's own application. */
  readonly #named: ReadonlySet<string>;
  /** What Convex refuses of the application's calls, where its tables have numbers. */
  readonly refusals: Refusals | undefined;
  readonly #documents: ReadonlyMap<string, Validator>;

  /** Whether a write of `table` is the application's, which Convex holds to its schema and gives
   * its system fields: a preparation's rows ({@link unlimited}) keep theirs, as an import's do. */
  applied(table: string): boolean {
    return this.refusals !== undefined && !this.unlimited && table.startsWith(ROOT);
  }

  /** Each application table's number, which its inserts' ids spell as Convex's do, by its key. */
  readonly #numbers = new Map<string, number>();
  /** Each number's table key. */
  readonly #owners = new Map<number, string>();
  /** The number the next table no schema names takes. */
  #next = 0;
  /** `_storage`'s number, below every application table's (from 10,001). */
  static readonly STORAGE = 10_000;
  /** `_scheduled_functions`' number, below it. */
  static readonly SCHEDULED = 9_999;
  /** Each application table's indexes, by name, with the fields each orders by, by its key. */
  private readonly indexes: ReadonlyMap<string, ReadonlyMap<string, string[]>>;

  /** The key of the table the application's functions name `table`: Convex keys a table by its
   * component path and name, so the root's and the component's tables of one name are two (an
   * app's `invites` and the keyring's), whether a schema names the root's or not. A harness's own
   * application, which numbers none, keeps its names. */
  rooted(table: string): string {
    return this.#named.size === 0 || table.startsWith("_") ? table : ROOT + table;
  }

  /** The key of the table a harness names `table`: one of the component's keeps its name unless the
   * application's schema names it too, a mounted component's is its path, and any other is the
   * application's ({@link rooted}). */
  scoped(table: string): string {
    const component = DECLARED.has(table) && !this.#named.has(table);
    return component || table.includes(ROOT) ? table : this.rooted(table);
  }

  #file(key: string, number: number): void {
    this.#numbers.set(key, number);
    this.#owners.set(number, key);
    this.#next = Math.max(this.#next, number + 1);
  }

  /** The number the table keyed `key` spells its ids by, if it has one. */
  numbered(key: string): number | undefined {
    return this.#numbers.get(key);
  }

  /** The key of the table `number` is. */
  owner(number: number): string | undefined {
    return this.#owners.get(number);
  }

  /** The number an insert's id spells: a table no schema names takes the next one at its first
   * insert, which creates it, as Convex's does. */
  number(key: string): number | undefined {
    if (!this.#numbers.has(key) && key.startsWith(ROOT)) this.#file(key, this.#next);
    return this.#numbers.get(key);
  }

  /** A table key's name, as Convex's metrics and the application's validator name it. */
  static named(this: void, key: string): string {
    return key.startsWith(ROOT) ? key.slice(ROOT.length) : key;
  }

  get metering(): boolean {
    return this.#writing > 0 && this.paused === 0;
  }

  meter(counter: keyof Versions["metered"], by: number): void {
    if (this.metering) this.metered[counter] += by;
  }

  /** `bytes` counts the component's documents alone: an application row's write is the
   * handler's, whose size plain Convex's mutation pays alike. */
  wrote(table: string, doc: Doc): void {
    this.meter("written", 1);
    if (COMPONENT.has(table)) this.meter("bytes", DocumentSize.value(doc));
  }
  readonly #indexed = new Map<string, string[]>();
  #created = 0;

  /** The most items any array of `value` holds, at any depth: past Convex's 8,192 an array, a
   * function's arguments, its value or a document fails untyped (`MAX_ARRAY_LEN`). */
  static most(this: void, value: unknown): number {
    if (Array.isArray(value))
      return value.reduce<number>(
        (most, item) => Math.max(most, Versions.most(item)),
        value.length,
      );
    if (value === null || typeof value !== "object" || value instanceof ArrayBuffer) return 0;
    return Object.values(value).reduce<number>(
      (most, item) => Math.max(most, Versions.most(item)),
      0,
    );
  }

  /** Each argument or answer past Convex's 8,192 items an array, and each document a longest `_id`
   * would take past its 1 MiB, that a call would fail on untyped, by what held it, the most items or
   * bytes it held: counted, never thrown, so every row still counts. */
  readonly past = new Map<string, number>();

  bounded(what: string, value: unknown): void {
    const most = Versions.most(value);
    if (most > LIMITS.arrayItems) this.past.set(what, Math.max(most, this.past.get(what) ?? 0));
  }

  /** Throws as Convex refuses the write: a document of a component table its schema refuses, and one
   * of any table past the bytes or the items an array a document may hold. A component's document is
   * measured at the longest `_id`, for the `_id` it has here is shorter than any of Convex's; an
   * application's at its own, and one a longest `_id` would take past is counted ({@link past}). */
  stored(table: string, doc: Doc): void {
    const declared = DECLARED.get(table);
    if (declared !== undefined) {
      const fields = Object.entries(doc).filter(([key]) => !key.startsWith("_"));
      validateJson(
        resolved(Object.fromEntries(fields), 0n),
        declared,
        worded.document(table),
        this,
      );
    }
    if (this.applied(table)) {
      const validator = this.#documents.get(Versions.named(table));
      if (validator !== undefined)
        Refusals.schema(
          Versions.named(table),
          validator,
          Value.object(resolved(doc, 2n ** 63n - 1n)),
        );
    }
    const bytes = DocumentSize.measure({ ...doc, _id: undefined }, LIMITS.longestId);
    const refused =
      DocumentSize.refusal(declared === undefined ? DocumentSize.value(doc) : bytes) ??
      DocumentSize.items(Versions.most(doc));
    if (refused !== undefined) throw new ApplicationError(refused);
    const what = `a ${table} document`;
    if (bytes > LIMITS.documentBytes)
      this.past.set(`${what}'s bytes`, Math.max(bytes, this.past.get(`${what}'s bytes`) ?? 0));
  }

  /** Whether `id` names a row of `table`: an application table's by the number it spells, any
   * other's by its prefix. */
  holds(table: string, id: string): boolean {
    const number = this.numbered(table);
    return number === undefined ? id.startsWith(`${table}:`) : TableNumber.decode(id) === number;
  }

  /** The fields `index` of `table` orders by, as the component's schema declares them. */
  fields(table: string, index: string): string[] {
    if (index === "by_creation_time") return ["_creationTime"];
    const key = `${table}.${index}`;
    const held = this.#indexed.get(key);
    if (held !== undefined) return held;
    const declared = Object.entries(schema.tables).find(([name]) => name === table)?.[1];
    const found =
      this.indexes.get(table)?.get(index) ??
      declared?.[" indexes"]().find(({ indexDescriptor }) => indexDescriptor === index)?.fields;
    if (found === undefined) throw new ApplicationError(`Index ${Versions.named(key)} not found.`);
    const fields = [...found.filter((field) => field !== "_creationTime"), "_creationTime"];
    this.#indexed.set(key, fields);
    return fields;
  }

  create(): number {
    this.#created += 1;
    return this.#created;
  }

  /** The bytes every committed mutation wrote, by table: each document as it stood after. */
  readonly written = new Map<string, number>();

  /** The newest version's index. */
  get now(): number {
    return this.#versions.length - 1;
  }

  /** The snapshot timestamp of `version`, the commit timestamp of the mutation it commits. */
  static ts(version: number): bigint {
    return 1_000_000n + 1_000n * BigInt(version);
  }

  /** The limit `getTransactionMetrics` counts `metric`'s remaining from: Convex's own, less where a
   * nested call caps it. */
  static #limit(this: void, metric: string, txn: Txn): number {
    const capped = CAPPED.find((each) => each === metric);
    return capped === undefined ? Number.MAX_SAFE_INTEGER : txn.room(capped);
  }

  #ctx(txn: Txn, version: number): Ctx {
    const snapshot = Versions.ts(version);
    return {
      version,
      db: txn.db,
      app: txn.app,
      mounted: (mount) => txn.mounted(mount),
      meta: {
        getSnapshotTs: () => snapshot,
        getTransactionMetrics: async () =>
          Object.fromEntries(
            Object.entries(txn.used).map(([metric, used]) => [
              metric,
              {
                used,
                remaining:
                  (this.unlimited && metric !== "databaseQueries"
                    ? Number.MAX_SAFE_INTEGER
                    : Versions.#limit(metric, txn)) - used,
              },
            ]),
          ),
      },
      // The fold's one nested query, its writers' stale lows: none past 0.
      runQuery: async (_: unknown, args: { writers: string[] }) => args.writers.map(() => 0),
      mark: () => txn.mark(),
      scheduled: (caller, called) => txn.scheduled(caller, called),
      load: (context) => txn.load(context),
      loads: (caller, called) => txn.loads(caller, called),
      interval: (key) => txn.interval(key),
      validate: (caller, called, mount) => txn.validate(caller, called, mount),
      bound: async (handed, body) => await txn.bound(handed, body),
      journaled: async (body) => await txn.journaled(body),
      used: txn.used,
    };
  }

  /** A query at `version` (a stale snapshot when older than {@link now}). */
  /** `body` at `version`, a query run with `subscribed`'s journal, which the run's own replaces,
   * thrown or not, none where no page ran; a run no subscription made starts with none. */
  async read<T>(
    version: number,
    body: (ctx: Ctx) => Promise<T>,
    subscribed?: { journal?: string | undefined },
  ): Promise<T> {
    const base = this.#versions[Math.max(0, Math.min(version, this.now))];
    if (base === undefined) throw new EmbeddedInvariantError("oracle store: no version");
    const at = Math.max(0, Math.min(version, this.now));
    const txn = new Txn(base, this, false, at);
    txn.prior = subscribed?.journal;
    try {
      return await body(this.#ctx(txn, at));
    } finally {
      // A run that throws keeps its reads and its journal: Convex holds its subscription on them.
      this.queried = txn.reads;
      if (subscribed !== undefined) subscribed.journal = txn.journal;
    }
  }

  static #sited = 0;

  /** The read stacks captured so far, in every store. */
  static get sited(): number {
    return Versions.#sited;
  }

  /** Whether a check names where this store's reads were made ({@link Costs}): only then is a
   * read's stack captured. */
  sited = false;

  /** The function running now, which a read or a write names. */
  get by(): string {
    return this.calling[this.calling.length - 1] ?? this.op;
  }

  /** The stack where a read is made, where a check names it ({@link sited}), formatted only where a
   * conflict does. */
  site(): Site | undefined {
    if (!this.sited) return undefined;
    Versions.#sited += 1;
    const site = {};
    const limit = Error.stackTraceLimit;
    Error.stackTraceLimit = 32;
    Error.captureStackTrace(site);
    Error.stackTraceLimit = limit;
    return site;
  }

  /** The deployment's frame `site` read at, as `src/<path>:<line>`: the first frame outside the
   * oracle, read through the bundle's source map. */
  static where(this: void, site: Site | undefined): string {
    for (const line of (site?.stack ?? "").split("\n").slice(1)) {
      const found = /\(?([^\s()]+):([0-9]+):[0-9]+\)?$/.exec(line.trim());
      const [, path = "", at = ""] = found ?? [];
      const inside = /packages\/embedded\/(.*)$/.exec(path)?.[1];
      if (
        inside === undefined ||
        inside.startsWith("bench/oracle/") ||
        inside.includes("node_modules")
      )
        continue;
      return `${inside}:${at}`;
    }
    return "unknown";
  }

  /**
   * A mutation, committed as the next version unless it throws: on the newest version, or, where
   * `at` names an older one, on that snapshot, as Convex runs a mutation that began before the
   * commits since. Its commit checks its read set against every write committed past its snapshot
   * (Convex's OCC, {@link overlap}); a read one landed in is a {@link Conflict}, and the mutation
   * runs again on the newest version, as Convex retries it. Its writes commit onto the newest
   * version, document by document.
   */
  async write<T>(body: (ctx: Ctx) => Promise<T>, at = this.now): Promise<T> {
    for (let snapshot = Math.min(at, this.now); ; snapshot = this.now) {
      const base = this.#versions[snapshot];
      if (base === undefined) throw new EmbeddedInvariantError("oracle store: no version");
      const txn = new Txn(base, this, true, snapshot);
      this.lost = undefined;
      this.#writing += 1;
      const out = await body(this.#ctx(txn, snapshot)).finally(() => {
        this.#writing -= 1;
      });
      if (this.lost !== undefined) throw new Error(Limit.text("databaseQueries"));
      const met = this.#met(txn.reads, snapshot);
      if (met.length > 0) {
        this.conflicts.push(...met);
        continue;
      }
      this.#commit(txn, snapshot);
      return out;
    }
  }

  /** The conflicts `reads`, made on `snapshot`, meet in the commits past it. */
  #met(reads: readonly Read[], snapshot: number): Conflict[] {
    const out: Conflict[] = [];
    const attempt = (this.#attempts += 1);
    const rewritten = new Set(
      reads.flatMap((read) =>
        read.rewrite === true && !("index" in read) ? [`${read.table}\0${read.id}`] : [],
      ),
    );
    const rewrote = (read: Read): boolean =>
      !("index" in read) && rewritten.has(`${read.table}\0${read.id}`);
    for (let version = snapshot + 1; version <= this.now; version += 1) {
      const writes = this.#writes[version] ?? [];
      for (const read of this.overlap(reads, writes)) {
        const write = writes.find((each) => this.overlap([read], [each]).length > 0);
        if (write !== undefined)
          out.push({
            read,
            write,
            reader: this.op,
            writer: this.#ops[version] ?? "",
            rewrote: rewrote(read),
            attempt,
          });
      }
    }
    for (const read of reads) {
      if ("index" in read) continue;
      const was = this.outside(read.table, snapshot, read.id);
      if (was === undefined) continue;
      for (let version = snapshot + 1; version <= this.now; version += 1) {
        const then = this.outside(read.table, version, read.id);
        if (Value.equal(then ?? null, was)) continue;
        const writer = this.#ops[version] ?? "";
        const write = {
          table: read.table,
          id: read.id,
          before: was ?? undefined,
          after: then ?? undefined,
          by: writer,
        };
        out.push({ read, write, reader: this.op, writer, rewrote: rewrote(read), attempt });
        break;
      }
    }
    return out;
  }

  #commit(txn: Txn, snapshot: number): void {
    const ts = Versions.ts(this.now + 1);
    const distinct = new Map<string, { table: string; id: string }>();
    for (const { table, id } of txn.writes) distinct.set(`${table}\0${id}`, { table, id });
    const stamped = [...distinct.values()].filter(({ table, id }) => {
      const doc = txn.table(table).get(id);
      return doc !== undefined && resolved(doc, ts, this.stamping) !== doc;
    });
    for (const { table, id } of stamped) txn.filed(table, id, false);
    for (const doc of txn.written)
      for (const [key, held] of Object.entries(doc)) doc[key] = resolved(held, ts, this.stamping);
    for (const { table, id } of stamped) txn.filed(table, id, true);
    if (snapshot === this.now) this.#versions.push(txn.tables);
    else {
      const tables = new Map(this.newest);
      for (const { table, id, after } of txn.writes) {
        const held = tables.get(table) ?? new Rows<Doc>();
        tables.set(table, after === undefined ? held.without(id) : held.with(id, after));
      }
      this.#versions.push(tables);
    }
    this.#writes.push(txn.writes);
    this.#ops.push(this.op);
    if (this.tombs !== undefined) {
      const first = new Map<string, Write>();
      for (const write of txn.writes) if (!first.has(write.id)) first.set(write.id, write);
      for (const { table, id, before } of first.values()) {
        if (before === undefined) continue;
        const named = Versions.named(table);
        const held = this.tombs.get(named) ?? [];
        held.push({ before, after: txn.table(table).get(id) });
        this.tombs.set(named, held);
      }
    }
    for (const { table: key, after } of txn.writes) {
      const table = Versions.named(key);
      this.written.set(
        table,
        (this.written.get(table) ?? 0) + (after === undefined ? 0 : DocumentSize.value(after)),
      );
    }
    this.footprint = { reads: txn.reads, writes: txn.writes };
    this.spent = txn.used;
    const rows: Record<string, number> = {};
    for (const key of new Set(txn.writes.map(({ table, id }) => `${table}\u0000${id}`))) {
      const table = Versions.named(key.split("\u0000")[0] ?? "");
      rows[table] = (rows[table] ?? 0) + 1;
    }
    this.tabled = { ...txn.tabled, rows };
  }

  /** Every version after `version` undone, as if the mutations that committed them never ran. */
  drop(version: number): void {
    this.#versions.length = Math.max(1, version + 1);
    this.#writes.length = this.#versions.length;
    this.#ops.length = this.#versions.length;
  }

  /** What the commits after `version` wrote, oldest first. */
  since(version: number): Write[] {
    return this.#writes.slice(version + 1).flat();
  }

  /** The reads of `reads` a write of `writes` lands in, as Convex's OCC check finds them: a
   * document a point read named, or a written document (as it stood before or after) inside a
   * read range up to where its reader stopped. */
  overlap(reads: readonly Read[], writes: readonly Write[]): Read[] {
    return reads.filter((read) =>
      writes.some((write) => {
        if (write.table !== read.table) return false;
        if (!("index" in read)) return write.id === read.id;
        const fields = this.fields(read.table, read.index);
        return [write.before, write.after].some(
          (doc) =>
            doc !== undefined &&
            Scan.within(doc, read.bounds) &&
            (read.from === undefined || Scan.past(fields, doc, read.from, read.desc)) &&
            (read.to === undefined || !Scan.past(fields, doc, read.to, read.desc)) &&
            (read.until === undefined || Scan.compare(fields, doc, read.until, read.desc) <= 0),
        );
      }),
    );
  }

  /** Whether `table` held `id` at `version`. */
  held(version: number, table: string, id: string): boolean {
    return this.#versions[version]?.get(table)?.has(id) === true;
  }

  /** The documents of `table` at the newest version. */
  count(table: string): number {
    return this.#versions[this.now]?.get(table)?.size ?? 0;
  }

  /** Every table at the newest version, which no later commit changes. */
  get newest(): Tables {
    return this.#versions[this.now] ?? new Map();
  }

  /** The documents `table` holds at the newest version. */
  docs(table: string): readonly Doc[] {
    return [...(this.#versions[this.now]?.get(table)?.values() ?? [])];
  }
}
