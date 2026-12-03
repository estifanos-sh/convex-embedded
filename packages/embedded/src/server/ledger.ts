import type { Value } from "convex/values";

import type { Touched as Row } from "./batch";
import type { Fence, Inserted } from "../../../../docs/spec/fields/log.yaml";
import type { Seated } from "../../../../docs/spec/mutations/nested.yaml";
import type { Inserted as InsertedLaw } from "../../../../docs/spec/mutations/revisions.yaml";

/** A row a run wrote, by table and id. */
interface Touched {
  readonly table: string;
  readonly id: string;
  inserted: boolean;
  deleted: boolean;
  plain: boolean;
  /** {@link Fence}: whether a plain write of it changed it, which Convex writes and the log fences. */
  changed: boolean;
  order: number;
  insert?: number;
  /** {@link InsertedLaw}: of the rows of its table the run itself inserted, which this was. */
  place?: number;
}

/**
 * A value the run wrote last: `known` while the run holds it, else its row holds it, a nested
 * call having written it; `seated` once its row holds it.
 */
interface Entry {
  value: Value | undefined;
  known: boolean;
  seated: boolean;
  order: number;
}

/** The values a run holds of one row, by field. */
interface Written {
  readonly table: string;
  readonly id: string;
  readonly fields: Map<string, Entry>;
}

/** The value a field's row holds, `null` for none. */
type Reader = (table: string, id: string, field: string) => Promise<Value>;

type Counters = { order: number; inserts: number; tables: Record<string, number> };

const key = (table: string, id: string): string => `${table}\u0000${id}`;

/**
 * What a replicated mutation's run wrote through its capture ({@link Seated}): each row it wrote,
 * whether it inserted it (and in which order) and wrote it plainly, and each collaborative value it
 * and its nested calls wrote last, which a row it seated holds. Rows and values keep the order they
 * were first written in, counted across the run and its nested calls.
 */
export class Ledger {
  /** Keyed by id alone: a hosted id names a row of one table, a minted one spells its table. */
  readonly #rows = new Map<string, Touched>();
  readonly #values = new Map<string, Written>();
  /** The rows of `#values` that may hold a value their row does not, which a seat walks alone. */
  readonly #unseated = new Set<string>();
  #order = 0;
  #inserts = 0;
  /** How many rows of each table the run and its nested calls inserted. */
  #tables: Record<string, number> = {};
  /** How many rows of each table the run wrote plainly and did not insert. */
  readonly #plain = new Map<string, number>();
  /** Whether a nested call's rows or values joined these out of their order, which a read restores once. */
  #unsorted = false;

  constructor(private readonly reader: Reader) {}

  /** How far the run's rows, values and inserts have counted. */
  get counters(): Counters {
    return { order: this.#order, inserts: this.#inserts, tables: { ...this.#tables } };
  }

  insert(table: string, id: string): void {
    const place = this.#tables[table] ?? 0;
    this.#tables[table] = place + 1;
    this.#rows.set(id, {
      table,
      id,
      inserted: true,
      deleted: false,
      plain: true,
      changed: true,
      order: this.#order++,
      insert: this.#inserts++,
      place,
    });
  }

  /** {@link InsertedLaw} */
  place(id: string): number | undefined {
    return this.#rows.get(id)?.place;
  }

  /** A write of row `id`, `plain` where it names a plain field and `changed` where it changed the
   * document ({@link Fence}). */
  track(table: string, id: string, plain: boolean, changed = plain): void {
    const held = this.#rows.get(id);
    if (held === undefined) {
      const row = {
        table,
        id,
        inserted: false,
        deleted: false,
        plain,
        changed,
        order: this.#order++,
      };
      this.#rows.set(id, row);
      this.#count(row, 1);
      return;
    }
    held.changed ||= changed;
    if (plain && !held.plain) {
      held.plain = true;
      this.#count(held, 1);
    }
  }

  /** How many rows of `table` the run and its nested calls wrote plainly and did not insert. */
  plainly(table: string): number {
    return this.#plain.get(table) ?? 0;
  }

  /** Counts `row` by `by` in {@link plainly} where it is a plain write of a row not inserted. */
  #count(row: Touched, by: 1 | -1): void {
    if (row.plain && !row.inserted)
      this.#plain.set(row.table, (this.#plain.get(row.table) ?? 0) + by);
  }

  /** Whether the run wrote row `id`, which it did not insert. */
  wrote(id: string): boolean {
    return this.#rows.get(id)?.inserted === false;
  }

  plain(id: string): boolean {
    return this.#rows.get(id)?.plain === true;
  }

  write(table: string, id: string, field: string, value: Value, seated = false): void {
    const { fields } = this.#written(table, id);
    const order = fields.get(field)?.order ?? this.#order++;
    fields.set(field, { value, known: true, seated, order });
    if (!seated) this.#unseated.add(key(table, id));
  }

  /** The value an insert of row `id` wrote: the row holds it, until `write` replaces it. */
  seed(table: string, id: string, field: string, value: Value): void {
    this.write(table, id, field, value, true);
  }

  /** Row `id` was deleted: the values the run wrote to it are gone with it, as Convex's are. */
  drop(table: string, id: string): void {
    const held = this.#rows.get(id);
    if (held !== undefined) held.deleted = true;
    this.#values.delete(key(table, id));
    this.#unseated.delete(key(table, id));
  }

  #written(table: string, id: string): Written {
    const held = this.#values.get(key(table, id));
    if (held !== undefined) return held;
    const written = { table, id, fields: new Map<string, Entry>() };
    this.#values.set(key(table, id), written);
    return written;
  }

  /** Each collaborative value the run holds of the row, which its row may not. */
  *written(table: string, id: string): Generator<[string, unknown]> {
    for (const [field, { value, known }] of this.#values.get(key(table, id))?.fields ?? [])
      if (known) yield [field, value];
  }

  /** Whether the run or a nested call of it wrote the row's field. */
  has(table: string, id: string, field: string): boolean {
    return this.#values.get(key(table, id))?.fields.has(field) === true;
  }

  /** The row's field as the run left it, a nested call's write read from its row; none where
   * neither the run nor its calls wrote it. */
  async left(
    table: string,
    id: string,
    field: string,
  ): Promise<{ value: Value | undefined } | undefined> {
    const entry = this.#values.get(key(table, id))?.fields.get(field);
    if (entry === undefined) return undefined;
    if (!entry.known) {
      entry.value = await this.reader(table, id, field);
      entry.known = true;
    }
    return { value: entry.value };
  }

  /** Whether the run or a nested call of it inserted row `id`. */
  inserted(id: string): boolean {
    return this.#rows.get(id)?.inserted === true;
  }

  /** Each row the run wrote, in the order it first wrote them. */
  rows(): IterableIterator<Readonly<Touched>> {
    this.#sort();
    return this.#rows.values();
  }

  #sort(): void {
    if (!this.#unsorted) return;
    this.#unsorted = false;
    const sorted = [...this.#rows].sort(([, a], [, b]) => a.order - b.order);
    this.#rows.clear();
    for (const [row, touched] of sorted) this.#rows.set(row, touched);
    const values = [...this.#values];
    this.#values.clear();
    const first = ({ fields }: Written) =>
      Math.min(...[...fields.values()].map(({ order }) => order));
    for (const [row, written] of values.sort(([, a], [, b]) => first(a) - first(b)))
      this.#values.set(row, {
        ...written,
        fields: new Map([...written.fields].sort(([, a], [, b]) => a.order - b.order)),
      });
  }

  inserts(): Array<{ ordinal: number; table: string; id: string }> {
    return [...this.rows()]
      .flatMap(({ table, id, insert }) =>
        insert === undefined ? [] : [{ ordinal: insert, table, id }],
      )
      .sort((a, b) => a.ordinal - b.ordinal);
  }

  /** Each value the run seeded a row it inserted with, by field path. */
  async initializers(): Promise<
    Array<{ table: string; rowId: string; field: string; value: unknown }>
  > {
    return (await this.#entries(true)).map(({ table, id, field, value }) => ({
      table,
      rowId: id,
      field,
      value,
    }));
  }

  /** Each collaborative field of a row the run did not insert that it wrote, with its last value. */
  async merged(): Promise<Array<{ table: string; id: string; field: string; value: unknown }>> {
    return await this.#entries(false);
  }

  async #entries(inserted: boolean) {
    this.#sort();
    const out: Array<{ table: string; id: string; field: string; value: unknown }> = [];
    for (const { table, id, fields } of this.#values.values()) {
      if (this.#rows.get(id)?.inserted !== inserted) continue;
      for (const [field, entry] of fields) {
        if (!entry.known) {
          entry.value = await this.reader(table, id, field);
          entry.known = true;
        }
        out.push({ table, id, field, value: entry.value });
      }
    }
    return out;
  }

  /** {@link Inserted}: each row's values its row does not hold (of a row it inserted, when
   * `inserted`, and each field of another row `born` names by row and field). */
  unseated(
    inserted: boolean,
    born: ReadonlySet<string> = new Set(),
  ): Array<{
    table: string;
    id: string;
    fields: Array<{ field: string; value: Value | undefined }>;
  }> {
    return [...this.#unseated].flatMap((row) => {
      const written = this.#values.get(row);
      const whole =
        !inserted || (written !== undefined && this.#rows.get(written.id)?.inserted === true);
      if (!whole && born.size === 0) return [];
      const unseated = [...(written?.fields ?? [])].flatMap(([field, { value, seated }]) =>
        seated || !(whole || born.has(`${row}\u0000${field}`)) ? [] : [{ field, value }],
      );
      if (written === undefined || unseated.length === 0) {
        if (whole) this.#unseated.delete(row);
        return [];
      }
      return [{ table: written.table, id: written.id, fields: unseated }];
    });
  }

  /** Row `id`'s values now stand in it. */
  seated(table: string, id: string): void {
    for (const entry of this.#values.get(key(table, id))?.fields.values() ?? [])
      entry.seated = true;
    this.#unseated.delete(key(table, id));
  }

  /** What a nested call reports up to its caller: each row and each field it and its calls wrote. */
  get answer(): {
    rows: Row[];
    fields: Array<{ table: string; rowId: string; field: string; order: number }>;
  } {
    return {
      rows: [...this.rows()].map(
        ({ table, id, inserted, deleted, plain, changed, order, insert }) => ({
          table,
          rowId: id,
          inserted,
          ...(deleted ? { deleted } : {}),
          plain,
          ...(changed ? { changed } : {}),
          order,
          ...(insert === undefined ? {} : { insert }),
        }),
      ),
      fields: [...this.#values.values()].flatMap(({ table, id, fields }) =>
        [...fields].map(([field, { order }]) => ({ table, rowId: id, field, order })),
      ),
    };
  }

  /**
   * Takes up what a nested call answered: the rows it wrote, beside those the run wrote, and each
   * field it wrote, which its row holds now; the run counts on from `counters`.
   */
  absorb(
    rows: readonly Row[],
    fields: readonly { table: string; rowId: string; field: string; order: number }[],
    counters: Counters,
  ): void {
    for (const row of rows) {
      const held = this.#rows.get(row.rowId);
      if (held === undefined) {
        const touched: Touched = {
          table: row.table,
          id: row.rowId,
          inserted: row.inserted,
          deleted: row.deleted === true,
          plain: row.plain,
          changed: row.changed === true,
          order: row.order,
          ...(row.insert === undefined ? {} : { insert: row.insert }),
        };
        this.#rows.set(row.rowId, touched);
        this.#count(touched, 1);
      } else {
        this.#count(held, -1);
        held.inserted ||= row.inserted;
        held.deleted ||= row.deleted === true;
        held.plain ||= row.plain;
        held.changed ||= row.changed === true;
        held.order = Math.min(held.order, row.order);
        held.insert ??= row.insert;
        this.#count(held, 1);
      }
    }
    for (const { table, rowId, field, order } of fields) {
      const { fields: held } = this.#written(table, rowId);
      const before = held.get(field)?.order ?? order;
      held.set(field, {
        value: undefined,
        known: false,
        seated: true,
        order: Math.min(before, order),
      });
    }
    this.#order = counters.order;
    this.#inserts = counters.inserts;
    this.#tables = { ...counters.tables };
    this.#unsorted ||= rows.length > 0 || fields.length > 0;
  }
}
