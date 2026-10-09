import { column } from "../runtime/doc";
import { fieldValue } from "../schema/field";
import { encodeColKey } from "./keys";
import { pendingColumn } from "./types";
import type { Bound, ColValue, StoredDoc, TableDef } from "./types";
import type { End, Interval } from "../runtime/intervals";

const CREATION_TIME_COLUMN = "creation_time_ms";

const ID_COLUMN = "id";

/** The store's own byte collation of one index value. */
function encoded(value: ColValue): Uint8Array {
  return encodeColKey(value);
}

function compare(left: Uint8Array, right: Uint8Array): number {
  for (const [index, byte] of left.entries()) {
    const other = right[index];
    if (other === undefined) break;
    if (byte !== other) return byte - other;
  }
  return left.length - right.length;
}

function compareKeys(left: readonly Uint8Array[], right: readonly Uint8Array[]): number {
  for (const [index, key] of left.entries()) {
    const other = right[index];
    if (other === undefined) break;
    const difference = compare(key, other);
    if (difference !== 0) return difference;
  }
  return 0;
}

function orderable(value: unknown): value is number {
  return typeof value === "number" && Number.isFinite(value);
}

/** A bound with its edges in the store's byte collation. */
type Encoded =
  | { kind: "eq"; value: Uint8Array }
  | {
      kind: "range";
      lower: Uint8Array | undefined;
      lowerInclusive: boolean | undefined;
      upper: Uint8Array | undefined;
      upperInclusive: boolean | undefined;
    };

function encodeBound(bound: Bound): Encoded {
  if (bound.kind === "eq") return { kind: "eq", value: encoded(bound.value) };
  return {
    kind: "range",
    lower: bound.lower === undefined ? undefined : encoded(bound.lower),
    lowerInclusive: bound.lowerInclusive,
    upper: bound.upper === undefined ? undefined : encoded(bound.upper),
    upperInclusive: bound.upperInclusive,
  };
}

function outside(bound: Encoded, value: Uint8Array): boolean {
  if (bound.kind === "eq") return compare(value, bound.value) !== 0;
  if (bound.lower !== undefined) {
    const against = compare(value, bound.lower);
    if (against < 0 || (against === 0 && bound.lowerInclusive === false)) return true;
  }
  if (bound.upper !== undefined) {
    const against = compare(value, bound.upper);
    if (against > 0 || (against === 0 && bound.upperInclusive === false)) return true;
  }
  return false;
}

/**
 * A row's key in a window's columns: the encoded values of its leading columns up to the first it
 * holds no value for, and whether that is every column. Windows filed together share their table
 * and columns, so one row's key serves all of them.
 */
export interface RowKey {
  readonly parts: readonly Uint8Array[];
  readonly whole: boolean;
}

/**
 * A cached page's place in its index order, so a written row can be proven absent from it: a
 * row outside the scan's bounds, or past the last row of a page that filled and closed.
 */
export class Window {
  /** The key of the page's last row, derived when a write first asks whether it can follow it. */
  private lastKey: readonly Uint8Array[] | undefined | null = null;
  /**
   * The encoded value of a leading equality bound: a row whose first index column encodes to
   * anything else is outside the window, so pages are reached by it without testing each.
   */
  readonly point: string | undefined;
  private readonly encoded: readonly Encoded[];
  /** Each column's field path, `undefined` for the creation time and `null` for none. */
  private readonly fields: readonly (string | null | undefined)[];

  private constructor(
    table: TableDef,
    readonly columns: readonly string[],
    bounds: readonly Bound[],
    readonly order: "asc" | "desc",
    readonly closed: boolean,
    private readonly lastDoc: StoredDoc | undefined,
    /** The key the page resumed past, as far as the window's columns go, or none from the start. */
    private readonly start: Uint8Array[] | undefined,
  ) {
    this.encoded = bounds.map(encodeBound);
    const [first] = this.encoded;
    this.point = first?.kind === "eq" ? Window.code(first.value) : undefined;
    this.fields = columns.map((name) => {
      if (name === CREATION_TIME_COLUMN) return undefined;
      const def = table.columns.find((entry) => entry.name === name);
      return def === undefined ? null : (def.field ?? def.name);
    });
  }

  /** The window of a page read by `index` within `bounds`, or `undefined` when none can be proven. */
  static decode(
    table: TableDef,
    index: string | undefined,
    bounds: readonly Bound[],
    order: "asc" | "desc",
    closed: boolean,
    last: StoredDoc | undefined,
    resumed?: readonly ColValue[],
  ): Window | undefined {
    const columns = Window.columns(table, index);
    if (!columns) return undefined;
    if ((index === undefined && bounds.length > 0) || bounds.length > columns.length)
      return undefined;
    for (const [position, bound] of bounds.entries()) {
      const edges = bound.kind === "eq" ? [bound.value] : [bound.lower, bound.upper];
      if (edges.some((edge) => pendingColumn(edge))) return undefined;
      if (
        columns[position] === CREATION_TIME_COLUMN &&
        !edges.every((edge) => edge === undefined || orderable(edge))
      )
        return undefined;
    }
    const start = resumed
      ?.slice(0, columns.length)
      .map((value) => (pendingColumn(value) ? undefined : encoded(value)));
    if (start?.some((part) => part === undefined)) return undefined;
    return new Window(
      table,
      columns,
      bounds,
      order,
      closed,
      last,
      start?.flatMap((part) => (part === undefined ? [] : [part])),
    );
  }

  private static columns(table: TableDef, index: string | undefined): string[] | undefined {
    if (table.columns.some(({ name }) => name === CREATION_TIME_COLUMN || name === ID_COLUMN))
      return undefined;
    if (index === undefined) return [CREATION_TIME_COLUMN];
    const def = table.indexes.find((entry) => entry.name === index);
    if (!def) return undefined;
    if (!def.columns && def.fields.some((field) => field.startsWith("_"))) return undefined;
    const columns = def.columns ?? def.fields;
    if (columns.includes(ID_COLUMN)) return undefined;
    return columns.includes(CREATION_TIME_COLUMN)
      ? [...columns]
      : [...columns, CREATION_TIME_COLUMN];
  }

  /** The encoded first column of a row's key, comparable with `point`; `undefined` when unknown. */
  static head(key: RowKey): string | undefined {
    const [first] = key.parts;
    return first === undefined ? undefined : Window.code(first);
  }

  /** Encoded bytes as a string of one code unit each, ordered as the bytes are: never shown. */
  private static code(bytes: Uint8Array): string {
    let text = "";
    for (const byte of bytes) text += String.fromCharCode(byte);
    return text;
  }

  /** Whether the row of `row`'s key, one the page does not hold, provably cannot appear in it. */
  misses(row: RowKey): boolean {
    if (!row.whole) return false;
    const key = row.parts;
    for (const [index, bound] of this.encoded.entries()) {
      const value = key[index];
      if (value !== undefined && outside(bound, value)) return true;
    }
    // A row before the key the page resumed past, as far as its columns tell, is not in it; one
    // that ties it there may still follow it.
    if (this.start !== undefined) {
      const against = compareKeys(key, this.start);
      if (this.order === "asc" ? against < 0 : against > 0) return true;
    }
    if (!this.closed) return false;
    const last = this.last;
    if (!last) return false;
    const against = compareKeys(key, last);
    return this.order === "asc" ? against > 0 : against < 0;
  }

  /**
   * The keys a row can stand at and still appear in the page, in index order: past its start and
   * up to its last row when it closed, narrowed to a leading range bound on a side it leaves open.
   */
  get interval(): Interval {
    const [first] = this.encoded;
    const bound: Interval =
      first?.kind === "range"
        ? {
            lower:
              first.lower === undefined
                ? undefined
                : {
                    key: [Window.code(first.lower)],
                    side: first.lowerInclusive === false ? 1 : -1,
                  },
            upper:
              first.upper === undefined
                ? undefined
                : {
                    key: [Window.code(first.upper)],
                    side: first.upperInclusive === false ? -1 : 1,
                  },
          }
        : { lower: undefined, upper: undefined };
    const last = this.closed ? this.last : undefined;
    // Ends at a resumed key take its ties in, and ends at the last row take that row in.
    const start = (side: -1 | 1): End | undefined =>
      this.start === undefined ? undefined : { key: this.start.map(Window.code), side };
    const stop = (side: -1 | 1): End | undefined =>
      last === undefined ? undefined : { key: last.map(Window.code), side };
    return this.order === "asc"
      ? { lower: start(-1) ?? bound.lower, upper: stop(1) ?? bound.upper }
      : { lower: stop(-1) ?? bound.lower, upper: start(1) ?? bound.upper };
  }

  /**
   * A row's whole key comparable with the interval's ends: each value as the text of its encoded
   * bytes, whose code units order as the bytes do.
   */
  static text(key: RowKey): string[] | undefined {
    return key.whole ? key.parts.map(Window.code) : undefined;
  }

  private get last(): readonly Uint8Array[] | undefined {
    if (this.lastKey === null) {
      const key = this.lastDoc === undefined ? undefined : this.key(this.lastDoc);
      this.lastKey = key?.whole === true ? key.parts : undefined;
    }
    return this.lastKey;
  }

  /** `doc`'s key in the window's columns. */
  key(doc: StoredDoc): RowKey {
    const parts: Uint8Array[] = [];
    for (const field of this.fields) {
      if (field === null) return { parts, whole: false };
      if (field === undefined) {
        if (!orderable(doc._creationTime)) return { parts, whole: false };
        parts.push(encoded(doc._creationTime));
        continue;
      }
      let value: ColValue;
      try {
        value = column(fieldValue(doc, field));
      } catch {
        return { parts, whole: false };
      }
      if (pendingColumn(value)) return { parts, whole: false };
      parts.push(encoded(value));
    }
    return { parts, whole: true };
  }
}
