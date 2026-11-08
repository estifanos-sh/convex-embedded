import type { JoinHead, JoinHolding, JoinRow, JoinValue } from "../component/joins";
import type { Inserted } from "../../../../docs/spec/fields/log.yaml";
import type { Join } from "../../../../docs/spec/mutations/nested.yaml";
import type { Inserted as InsertedLaw } from "../../../../docs/spec/mutations/revisions.yaml";

/** A row a run wrote, by table and id. */
interface Touched {
  readonly table: string;
  readonly id: string;
  inserted: boolean;
  plain: boolean;
  order: number;
  insert?: number;
}

/** A value, and the flush that handed it to the join; none while only the run holds it. */
interface Entry {
  value: unknown;
  order: number;
  stamp?: number;
  /** Whether the row holds this value: its insert wrote it, and nothing since replaced it. */
  seeded?: true;
}

/** The values a run holds of one row, by field. */
interface Written {
  readonly table: string;
  readonly id: string;
  readonly fields: Map<string, Entry>;
}

/** A join's head of a value, as the run names it back, with the value when the join carried it. */
export type Head = Omit<JoinHead, "id"> & { readonly id: string; readonly value?: unknown };

/** What a run's join answers of the values it holds. */
export interface Held {
  heads(rows: readonly JoinHolding[]): Promise<readonly Head[]>;
  values(heads: readonly Head[]): Promise<readonly unknown[]>;
}

type Counters = { order: number; inserts: number; flushes: number; tables: Record<string, number> };

const key = (table: string, id: string): string => `${table}\u0000${id}`;

/**
 * What a replicated mutation's run wrote through its capture ({@link Join}): each row
 * it wrote, whether it inserted it (and in which order) and wrote it plainly, and each
 * collaborative value it wrote last, a row it inserted taking its values as seeds. A run whose
 * nested calls joined it holds here the rows it wrote since its last nested call, and the values
 * it wrote or read: its join holds the rest (`component/joins.ts`). After a nested call a read
 * takes from the join, by the rows it reaches, the values a flush other than the one that handed
 * them over wrote, and the run takes back its whole ledger the same way as its handler returns,
 * so no value crosses again to the run that wrote it. Rows and values keep the order they were
 * first written in, counted across the run and its nested calls.
 */
export class Ledger {
  readonly #rows = new Map<string, Touched>();
  readonly #values = new Map<string, Written>();
  /** The values written since the last flush, by row and field. */
  readonly #unflushed = new Map<string, { table: string; id: string; field: string }>();
  /** The rows whose values a read took from the join since the last nested call. */
  readonly #checked = new Set<string>();
  #held: Held | undefined;
  #order = 0;
  #inserts = 0;
  #flushes = 0;
  /** How many rows of each table the run and its nested calls inserted. */
  #tables: Record<string, number> = {};
  readonly #places = new Map<string, number>();

  /** How far the run's rows, values, inserts and flushes have counted. */
  get counters(): Counters {
    return {
      order: this.#order,
      inserts: this.#inserts,
      flushes: this.#flushes,
      tables: { ...this.#tables },
    };
  }

  insert(table: string, id: string): void {
    const place = this.#tables[table] ?? 0;
    this.#tables[table] = place + 1;
    this.#places.set(key(table, id), place);
    this.#rows.set(key(table, id), {
      table,
      id,
      inserted: true,
      plain: true,
      order: this.#order++,
      insert: this.#inserts++,
    });
  }

  /** {@link InsertedLaw} */
  place(table: string, id: string): number | undefined {
    return this.#places.get(key(table, id));
  }

  track(table: string, id: string, plain: boolean): void {
    const held = this.#rows.get(key(table, id));
    if (held === undefined)
      this.#rows.set(key(table, id), { table, id, inserted: false, plain, order: this.#order++ });
    else if (plain) held.plain = true;
  }

  write(table: string, id: string, field: string, value: unknown): void {
    const { fields } = this.#written(table, id);
    fields.set(field, { value, order: fields.get(field)?.order ?? this.#order++ });
    this.#unflushed.set(`${key(table, id)}\u0000${field}`, { table, id, field });
  }

  /** The value an insert of row `id` wrote: the row holds it, until `write` replaces it. */
  seed(table: string, id: string, field: string, value: unknown): void {
    this.write(table, id, field, value);
    const entry = this.#written(table, id).fields.get(field);
    if (entry !== undefined) entry.seeded = true;
  }

  /** Row `id` was deleted: the values the run wrote to it are gone with it, as Convex's are. */
  drop(table: string, id: string): void {
    const row = key(table, id);
    for (const field of this.#values.get(row)?.fields.keys() ?? [])
      this.#unflushed.delete(`${row}\u0000${field}`);
    this.#values.delete(row);
  }

  #written(table: string, id: string): Written {
    const held = this.#values.get(key(table, id));
    if (held !== undefined) return held;
    const written = { table, id, fields: new Map<string, Entry>() };
    this.#values.set(key(table, id), written);
    return written;
  }

  /** Takes from the join what it holds of `rowIds` that no read since the last call took. */
  async load(table: string, rowIds: readonly string[]): Promise<void> {
    const held = this.#held;
    if (held === undefined) return;
    const rows = rowIds.flatMap((rowId) =>
      this.#checked.has(key(table, rowId))
        ? []
        : [
            {
              table,
              rowId,
              held: [...(this.#values.get(key(table, rowId))?.fields ?? [])].map(
                ([field, { stamp }]) => (stamp === undefined ? { field } : { field, stamp }),
              ),
            },
          ],
    );
    if (rows.length === 0) return;
    for (const { rowId } of rows) this.#checked.add(key(table, rowId));
    await this.#take(held, await held.heads(rows));
  }

  /**
   * The values `heads` name that the run does not hold as the join does: a value the run wrote
   * since its last flush stands, and one it holds from the flush the head names is the same.
   */
  async #take(held: Held, heads: readonly Head[]): Promise<void> {
    const wanted = heads.filter(({ table, rowId, field, order, stamp }) => {
      const entry = this.#values.get(key(table, rowId))?.fields.get(field);
      if (entry === undefined) return true;
      entry.order = Math.min(entry.order, order);
      return entry.stamp !== undefined && entry.stamp !== stamp;
    });
    const read = await held.values(wanted.filter(({ value }) => value === undefined));
    let at = 0;
    for (const { table, rowId, field, order, stamp, value } of wanted)
      this.#written(table, rowId).fields.set(field, {
        value: value === undefined ? read[at++] : value,
        order,
        stamp,
      });
  }

  /** Each collaborative value the run and its nested calls wrote last to the row. */
  *written(table: string, id: string): Generator<[string, unknown]> {
    for (const [field, { value }] of this.#values.get(key(table, id))?.fields ?? [])
      yield [field, value];
  }

  /** Each row the run wrote, in the order it first wrote them. */
  rows(): IterableIterator<Readonly<Touched>> {
    return this.#rows.values();
  }

  inserts(): Array<{ ordinal: number; table: string; id: string }> {
    return [...this.#rows.values()]
      .flatMap(({ table, id, insert }) =>
        insert === undefined ? [] : [{ ordinal: insert, table, id }],
      )
      .sort((a, b) => a.ordinal - b.ordinal);
  }

  /** Each value the run seeded a row it inserted with, by field path. */
  initializers(): Array<{ table: string; rowId: string; field: string; value: unknown }> {
    return this.#entries(true).map(({ table, id, field, value }) => ({
      table,
      rowId: id,
      field,
      value,
    }));
  }

  /** {@link Inserted}: each value of a row the run inserted that the row does not hold. */
  unseated(): Array<{ table: string; id: string; field: string; value: unknown }> {
    return [...this.#values].flatMap(([row, { table, id, fields }]) =>
      this.#rows.get(row)?.inserted === true
        ? [...fields].flatMap(([field, { value, seeded }]) =>
            seeded === true ? [] : [{ table, id, field, value }],
          )
        : [],
    );
  }

  /** Each collaborative field of a row the run did not insert that it wrote, with its last value. */
  merged(): Array<{ table: string; id: string; field: string; value: unknown }> {
    return this.#entries(false);
  }

  #entries(inserted: boolean) {
    return [...this.#values].flatMap(([row, { table, id, fields }]) =>
      this.#rows.get(row)?.inserted === inserted
        ? [...fields].map(([field, { value }]) => ({ table, id, field, value }))
        : [],
    );
  }

  /**
   * What the run wrote since it last handed its join what it wrote, which its join takes up
   * before a nested call starts or as one returns, under the flush's stamp.
   */
  flush(): { rows: JoinRow[]; values: JoinValue[]; stamp: number } {
    const rows = [...this.#rows.values()].map(({ table, id, inserted, plain, order, insert }) => ({
      table,
      rowId: id,
      inserted,
      plain,
      order,
      ...(insert === undefined ? {} : { insert }),
    }));
    const stamp = this.#flushes;
    const values = [...this.#unflushed.values()].flatMap(({ table, id, field }) => {
      const entry = this.#values.get(key(table, id))?.fields.get(field);
      if (entry === undefined) return [];
      entry.stamp = stamp;
      return [{ table, rowId: id, field, order: entry.order, value: entry.value }];
    });
    this.#unflushed.clear();
    if (values.length > 0) this.#flushes++;
    return { rows, values, stamp };
  }

  /**
   * From a nested call on: the join holds the rows the run wrote, every value may have moved, and
   * the run counts from `counters` on.
   */
  hold(held: Held, counters: Counters): void {
    this.#held = held;
    this.#rows.clear();
    this.#checked.clear();
    this.#order = counters.order;
    this.#inserts = counters.inserts;
    this.#flushes = counters.flushes;
    this.#tables = { ...counters.tables };
  }

  /**
   * The run's whole ledger again, as it takes it back from its join once its handler returns: the
   * rows the join held, under those the run wrote since its last nested call, and the values the
   * heads name.
   */
  async absorb(rows: readonly JoinRow[], heads: readonly Head[]): Promise<void> {
    const held = this.#held;
    if (held === undefined) return;
    await this.#take(held, heads);
    this.#held = undefined;
    const since = new Map(this.#rows);
    this.#rows.clear();
    for (const row of rows) {
      const touched: Touched = {
        table: row.table,
        id: row.rowId,
        inserted: row.inserted,
        plain: row.plain,
        order: row.order,
        ...(row.insert === undefined ? {} : { insert: row.insert }),
      };
      const later = since.get(key(row.table, row.rowId));
      if (later !== undefined) {
        touched.inserted ||= later.inserted;
        touched.plain ||= later.plain;
        touched.order = Math.min(touched.order, later.order);
        touched.insert ??= later.insert;
      }
      since.set(key(row.table, row.rowId), touched);
    }
    for (const [row, touched] of [...since].sort(([, a], [, b]) => a.order - b.order))
      this.#rows.set(row, touched);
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
}
