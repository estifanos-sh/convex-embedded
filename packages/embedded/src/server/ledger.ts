import type { Value } from "convex/values";

import { Cells } from "../lib/cells";
import { Rows } from "../lib/rows";
import type { Touched as Row } from "./batch";
import type { Hold, Inserted, Contained } from "../../../../docs/spec/fields/log.yaml";
import type { Seated } from "../../../../docs/spec/mutations/nested.yaml";
import type { Inserted as InsertedLaw } from "../../../../docs/spec/mutations/revisions.yaml";
import type { Rooted, Unindexed } from "../../../../docs/spec/fields/sealed.yaml";

interface Touched {
  readonly table: string;
  readonly id: string;
  inserted: boolean;
  deleted: boolean;
  plain: boolean;
  /** {@link Hold} */
  changed: boolean;
  order: number;
  insert?: number;
  /** {@link InsertedLaw} */
  place?: number;
}

type Entry =
  | { known: true; value: Value; seated: boolean; order: number }
  | { known: false; seated: boolean; order: number };

interface Written {
  readonly table: string;
  readonly id: string;
  readonly fields: Map<string, Entry>;
}

type Reader = (table: string, id: string, field: string) => Promise<Value>;

type Counters = { order: number; inserts: number; tables: Record<string, number> };

/** {@link Seated} */
export class Ledger {
  readonly #rows = new Map<string, Touched>();
  readonly #values = new Rows<Written>();
  readonly #unseated = new Rows<true>();
  /** {@link Contained} */
  readonly #authored = new Cells();
  #order = 0;
  #inserts = 0;
  #tables: Record<string, number> = {};
  readonly #plain = new Map<string, number>();
  #unsorted = false;

  constructor(private readonly reader: Reader) {}

  get counters(): Counters {
    return { order: this.#order, inserts: this.#inserts, tables: { ...this.#tables } };
  }

  /** docs/spec/fields/lineage.yaml, Inline */
  next(table: string): number {
    return this.#tables[table] ?? 0;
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

  /** {@link Hold} */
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

  plainly(table: string): number {
    return this.#plain.get(table) ?? 0;
  }

  #count(row: Touched, by: 1 | -1): void {
    if (row.plain && !row.inserted)
      this.#plain.set(row.table, (this.#plain.get(row.table) ?? 0) + by);
  }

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
    if (seated) return;
    this.#unseated.set(table, id, true);
    this.author(table, id, field);
  }

  /** {@link Contained} */
  author(table: string, id: string, field: string): void {
    this.#authored.add(table, id, field);
  }

  /** {@link Rooted} */
  staged(table: string, id: string, field: string): Value | undefined {
    const held = this.#values.get(table, id)?.fields.get(field);
    return held?.known === true ? held.value : undefined;
  }

  /** {@link Unindexed} */
  forget(table: string, id: string, field: string): void {
    this.#values.get(table, id)?.fields.delete(field);
  }

  seed(table: string, id: string, field: string, value: Value): void {
    this.write(table, id, field, value, true);
  }

  drop(table: string, id: string): void {
    const held = this.#rows.get(id);
    if (held !== undefined) held.deleted = true;
    this.#values.delete(table, id);
    this.#unseated.delete(table, id);
  }

  #written(table: string, id: string): Written {
    const held = this.#values.get(table, id);
    if (held !== undefined) return held;
    const written = { table, id, fields: new Map<string, Entry>() };
    this.#values.set(table, id, written);
    return written;
  }

  written(table: string, id: string): [string, unknown][] {
    const fields = this.#values.get(table, id)?.fields;
    if (fields === undefined) return [];
    const known: [string, unknown][] = [];
    for (const [field, entry] of fields) if (entry.known) known.push([field, entry.value]);
    return known;
  }

  /** {@link Contained} */
  async authored(
    table: string,
    id: string,
    field: string,
  ): Promise<{ value: Value | undefined } | undefined> {
    if (this.#rows.get(id)?.deleted === true || !this.#authored.has(table, id, field))
      return undefined;
    return await this.left(table, id, field);
  }

  has(table: string, id: string, field: string): boolean {
    return this.#values.get(table, id)?.fields.has(field) === true;
  }

  async left(
    table: string,
    id: string,
    field: string,
  ): Promise<{ value: Value | undefined } | undefined> {
    const fields = this.#values.get(table, id)?.fields;
    const entry = fields?.get(field);
    if (entry === undefined || fields === undefined) return undefined;
    if (entry.known) return { value: entry.value };
    const value = await this.reader(table, id, field);
    fields.set(field, { known: true, value, seated: entry.seated, order: entry.order });
    return { value };
  }

  inserted(id: string): boolean {
    return this.#rows.get(id)?.inserted === true;
  }

  /** {@link Contained} */
  changed(table: string, id: string, field: string): boolean {
    return this.#rows.get(id)?.deleted === true || this.#authored.has(table, id, field);
  }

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
    const values = [...this.#values.entries()];
    this.#values.clear();
    const first = ({ fields }: Written) =>
      Math.min(...[...fields.values()].map(({ order }) => order));
    for (const [table, id, written] of values.sort(([, , a], [, , b]) => first(a) - first(b)))
      this.#values.set(table, id, {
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

  async initializers(): Promise<
    Array<{ table: string; rowId: string; field: string; value: Value }>
  > {
    return (await this.#entries(true)).map(({ table, id, field, value }) => ({
      table,
      rowId: id,
      field,
      value,
    }));
  }

  async merged(): Promise<Array<{ table: string; id: string; field: string; value: Value }>> {
    return await this.#entries(false);
  }

  async #entries(inserted: boolean) {
    this.#sort();
    const out: Array<{ table: string; id: string; field: string; value: Value }> = [];
    for (const [, , { table, id, fields }] of this.#values.entries()) {
      if (this.#rows.get(id)?.inserted !== inserted) continue;
      for (const [field, entry] of fields) {
        if (entry.known) {
          out.push({ table, id, field, value: entry.value });
          continue;
        }
        const value = await this.reader(table, id, field);
        fields.set(field, { known: true, value, seated: entry.seated, order: entry.order });
        out.push({ table, id, field, value });
      }
    }
    return out;
  }

  /** {@link Inserted} */
  unseated(inserted: boolean): Array<{
    table: string;
    id: string;
    fields: Array<{ field: string; value: Value | undefined }>;
  }> {
    return [...this.#unseated.entries()].flatMap(([table, id]) => {
      const written = this.#values.get(table, id);
      const whole =
        !inserted || (written !== undefined && this.#rows.get(written.id)?.inserted === true);
      if (!whole) return [];
      const unseated = [...(written?.fields ?? [])].flatMap(([field, entry]) =>
        entry.seated ? [] : [{ field, value: entry.known ? entry.value : undefined }],
      );
      if (written === undefined || unseated.length === 0) {
        if (whole) this.#unseated.delete(table, id);
        return [];
      }
      return [{ table: written.table, id: written.id, fields: unseated }];
    });
  }

  seated(table: string, id: string): void {
    for (const entry of this.#values.get(table, id)?.fields.values() ?? []) entry.seated = true;
    this.#unseated.delete(table, id);
  }

  /** {@link Seated} */
  get answer(): {
    rows: Row[];
    fields: Array<{ table: string; rowId: string; field: string; order: number }>;
    authored: Array<{ table: string; rowId: string; field: string }>;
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
      fields: [...this.#values.entries()].flatMap(([, , { table, id, fields }]) =>
        [...fields].map(([field, { order }]) => ({ table, rowId: id, field, order })),
      ),
      authored: [...this.#authored.entries()].map(([table, rowId, field]) => ({
        table,
        rowId,
        field,
      })),
    };
  }

  /** {@link Seated} */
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
