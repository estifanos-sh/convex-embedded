import { fieldValue } from "../schema/field";
import type { DocWrite, StoredDoc } from "../storage/types";
import { Ordered } from "../lib/ordered";
import { Value } from "./value";
import { materialize } from "./doc";

/**
 * One table's rows a mutation has staged over the store, as its queries read them: each row as
 * the handler sees it, the ids it deleted, and the rows kept in every order a query has asked
 * for. An order is built the first time a query reads it and kept in step with every later
 * write, so a query costs a seek and the rows it takes, never the table's staged rows.
 */
export class Overlay {
  readonly deleted = new Set<string>();
  /** Staged rows and deletions that hide a row the store may hold: a query reads past them. */
  shadows = 0;
  /** A staged write stands for its row until something reads it, which builds the row once. */
  private readonly rows = new Map<string, StoredDoc | DocWrite>();
  private readonly inserted = new Set<string>();
  private readonly orders = new Map<string, Ordered<StoredDoc>>();
  /** The stored row each staged write or delete stands in for, as the store holds it. */
  private readonly bases = new Map<string, StoredDoc>();
  private readonly baseOrders = new Map<string, Ordered<StoredDoc>>();

  get empty(): boolean {
    return this.rows.size === 0 && this.deleted.size === 0;
  }

  has(id: string): boolean {
    return this.rows.has(id);
  }

  /** Whether this mutation inserted the row `id`. */
  fresh(id: string): boolean {
    return this.inserted.has(id);
  }

  row(id: string): StoredDoc | undefined {
    const entry = this.rows.get(id);
    if (entry === undefined || "_id" in entry) return entry;
    const row = materialize(entry);
    this.rows.set(id, row);
    return row;
  }

  /** Records `row` as the stored row a write of `id` stands in for, or forgets it. */
  base(id: string, row: StoredDoc | undefined): void {
    const previous = this.bases.get(id);
    if (row === undefined) this.bases.delete(id);
    else this.bases.set(id, row);
    for (const [key, order] of this.baseOrders) {
      const next = previous === undefined ? order : order.delete(previous);
      this.baseOrders.set(key, row === undefined ? next : next.insert(row));
    }
  }

  /** Whether a stored row of `id` is recorded as one a write stands in for. */
  based(id: string): boolean {
    return this.bases.has(id);
  }

  /** The stored rows the staged rows and deletes stand in for, ascending by `fields`. */
  shadowed(fields: readonly string[]): Ordered<StoredDoc> {
    const key = fields.join("\0");
    let order = this.baseOrders.get(key);
    if (order === undefined) {
      order = Overlay.order(fields);
      for (const row of this.bases.values()) order = order.insert(row);
      this.baseOrders.set(key, order);
    }
    return order;
  }

  /** The staged rows ascending by `fields`, which end in `_id`; the handle never changes after. */
  ordered(fields: readonly string[]): Ordered<StoredDoc> {
    const key = fields.join("\0");
    let order = this.orders.get(key);
    if (order === undefined) {
      order = Overlay.order(fields);
      for (const id of this.rows.keys()) {
        const row = this.row(id);
        if (row !== undefined) order = order.insert(row);
      }
      this.orders.set(key, order);
    }
    return order;
  }

  write(id: string, written: StoredDoc | DocWrite | undefined): void {
    const before = this.shadowing(id);
    const previous = this.rows.get(id);
    if (previous === written) return;
    if (written === undefined) this.rows.delete(id);
    else this.rows.set(id, written);
    // An order holds built rows: every row it was built from, and each written while it stands.
    for (const [key, order] of this.orders) {
      let next = previous !== undefined && "_id" in previous ? order.delete(previous) : order;
      const row = this.row(id);
      if (row !== undefined) next = next.insert(row);
      this.orders.set(key, next);
    }
    this.shadows += Number(this.shadowing(id)) - Number(before);
  }

  delete(id: string, deleted: boolean): void {
    const before = this.shadowing(id);
    if (deleted) this.deleted.add(id);
    else this.deleted.delete(id);
    this.shadows += Number(this.shadowing(id)) - Number(before);
  }

  /** Marks `id` as inserted by this mutation, so no stored row stands behind it. */
  insert(id: string, inserted: boolean): void {
    const before = this.shadowing(id);
    if (inserted) this.inserted.add(id);
    else this.inserted.delete(id);
    this.shadows += Number(this.shadowing(id)) - Number(before);
  }

  private static order(fields: readonly string[]): Ordered<StoredDoc> {
    return new Ordered<StoredDoc>((left, right) => {
      for (const field of fields) {
        const order = Value.compare(fieldValue(left, field), fieldValue(right, field));
        if (order !== 0) return order;
      }
      return 0;
    });
  }

  private shadowing(id: string): boolean {
    return (this.rows.has(id) || this.deleted.has(id)) && !this.inserted.has(id);
  }
}
