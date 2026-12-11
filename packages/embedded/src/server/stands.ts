import type { Value } from "convex/values";
import type { GenericDataModel, GenericDatabaseWriter, GenericDocument } from "convex/server";

import { memberKey } from "./capture";
import { Value as Values } from "../client/value";
import { fieldValue } from "../schema/field";
import { root } from "../schema/disclosure";
import type { Prepared } from "../../../../docs/spec/fields/log.yaml";
import type { Seated } from "../../../../docs/spec/mutations/nested.yaml";

/** A held field a record does not name, as its run reads it. */
interface Stood {
  readonly table: string;
  readonly rowId: string;
  readonly name: string;
  readonly read?: Value;
  readonly named?: true;
}

interface Entry {
  readonly read: Value;
  readonly named: boolean;
}

interface Fields {
  readonly table: string;
  readonly rowId: string;
  readonly entries: Map<string, Entry>;
}

/** {@link Seated}: a run's seat of a field its records read past its row: what the row held
 * before it, and the value the seat put there. */
export interface Seat {
  readonly before: Value | undefined;
  readonly value: unknown;
}

interface Seats {
  readonly table: string;
  readonly rowId: string;
  readonly fields: Map<string, Seat>;
}

/**
 * {@link Prepared}: what a run's records read of the held fields they do not name, by row then
 * field: the entries the run's first record was handed, and past each record those it took since,
 * so a run holds one entry a field, not one a record. A record reads a row's entries where it
 * names the row, and elsewhere only those of fields a record of the call named.
 */
export class Stands {
  readonly #rows = new Map<string, Fields>();
  /** {@link Seated}: the run's seats no record of it took since, by row then field. */
  readonly #seats = new Map<string, Seats>();
  /** {@link Seated}: what each field a record of the run left seated for the call's hold held
   * before it, by row and field: its row's value as the call's check read it, which a later
   * record reads where no entry stands, its row holding the seat. */
  readonly #left = new Map<string, Fields>();

  constructor(stood: readonly Stood[] = []) {
    this.add(stood);
  }

  /** Entries from the next record on: an entry with no read is back at its row's value. */
  add(stood: readonly Stood[]): void {
    for (const { table, rowId, name, read, named } of stood) {
      const key = memberKey(table, rowId);
      const fields = this.#rows.get(key);
      if (read !== undefined) {
        const entry = { read, named: named === true };
        if (fields === undefined)
          this.#rows.set(key, { table, rowId, entries: new Map([[name, entry]]) });
        else fields.entries.set(name, entry);
      } else if (fields !== undefined) {
        fields.entries.delete(name);
        if (fields.entries.size === 0) this.#rows.delete(key);
      }
    }
  }

  /** The row's fields that read other than the row holds them, for a record naming `rows`. */
  get(table: string, rowId: string, rows: ReadonlySet<string>): ReadonlyMap<string, Value> {
    const key = memberKey(table, rowId);
    const out = new Map<string, Value>();
    const all = rows.has(key);
    for (const [name, { read }] of this.#left.get(key)?.entries ?? []) out.set(name, read);
    for (const [name, { read, named }] of this.#rows.get(key)?.entries ?? [])
      if (all || named) out.set(name, read);
    return out;
  }

  /** {@link Seated}: a record of the run left the field seated for the call's hold, its row
   * holding `before` before it. */
  leave(table: string, rowId: string, field: string, before: Value): void {
    const key = memberKey(table, rowId);
    const row = this.#left.get(key) ?? { table, rowId, entries: new Map<string, Entry>() };
    this.#left.set(key, row);
    if (!row.entries.has(field)) row.entries.set(field, { read: before, named: true });
  }

  /** What the field reads in the run, where it reads other than its row holds it. */
  #read(key: string, field: string): Value | undefined {
    return (
      this.#rows.get(key)?.entries.get(field)?.read ?? this.#left.get(key)?.entries.get(field)?.read
    );
  }

  /** Every row's fields that read other than the row holds them, for a record naming `rows`
   * (mutations/nested.yaml, Seated: what a nested call must find in the rows). */
  *read(
    rows: ReadonlySet<string>,
  ): Generator<{ table: string; rowId: string; fields: ReadonlyMap<string, Value> }> {
    const keys = new Map([...this.#left, ...this.#rows]);
    for (const { table, rowId } of keys.values()) {
      const fields = this.get(table, rowId, rows);
      if (fields.size > 0) yield { table, rowId, fields };
    }
  }

  /** {@link Seated}: the run's seats of the row's fields. */
  seats(table: string, rowId: string): ReadonlyMap<string, Seat> | undefined {
    return this.#seats.size === 0 ? undefined : this.#seats.get(memberKey(table, rowId))?.fields;
  }

  /** {@link Seated}: the run seated `value` in the field, which held `before` before its first seat. */
  seat(
    table: string,
    rowId: string,
    field: string,
    before: Value | undefined,
    value: unknown,
  ): void {
    const key = memberKey(table, rowId);
    const row = this.#seats.get(key) ?? { table, rowId, fields: new Map<string, Seat>() };
    this.#seats.set(key, row);
    const held = row.fields.get(field);
    row.fields.set(field, { before: held === undefined ? before : held.before, value });
  }

  /** {@link Seated}: a record of the run writes the field, or stores or keeps it, from now on:
   * the run's seat of it is its record's, which the run no longer stores back. */
  take(table: string, rowId: string, field: string): Seat | undefined {
    const key = memberKey(table, rowId);
    const row = this.#seats.get(key);
    const held = row?.fields.get(field);
    if (row === undefined || held === undefined) return undefined;
    row.fields.delete(field);
    if (row.fields.size === 0) this.#seats.delete(key);
    return held;
  }

  /**
   * {@link Seated}: stores back each seat whose field no longer reads its value, or every seat
   * once the run's records ran (`all`), one patch a row, where its row still holds what the seat
   * put there; answers the patches.
   */
  async restore(db: GenericDatabaseWriter<GenericDataModel>, all: boolean): Promise<number> {
    let put = 0;
    for (const [key, { table, rowId, fields }] of this.#seats) {
      const back = [...fields].filter(
        ([field, { value }]) => all || !Values.equal(this.#read(key, field) ?? null, value ?? null),
      );
      if (back.length === 0) continue;
      for (const [field] of back) fields.delete(field);
      if (fields.size === 0) this.#seats.delete(key);
      const id = db.normalizeId(table, rowId);
      const current = id === null ? null : await db.get(table, id);
      if (id === null || current === null) continue;
      const stored: GenericDocument = { ...current };
      const tops = new Set<string>();
      for (const [field, { before, value }] of back) {
        if (!Values.equal(fieldValue(current, field) ?? null, value ?? null)) continue;
        if (before === undefined) Reflect.deleteProperty(stored, field);
        else stored[field] = before;
        tops.add(root(field));
      }
      if (tops.size === 0) continue;
      await db.patch(table, id, Object.fromEntries([...tops].map((top) => [top, stored[top]])));
      put++;
    }
    return put;
  }
}
