import { fieldValue } from "../schema/field";
import type { StoredDoc } from "../storage/types";
import { Ordered } from "../lib/ordered";
import { Value } from "./value";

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
  private readonly rows = new Map<string, StoredDoc>();
  private readonly inserted = new Set<string>();
  private readonly orders = new Map<string, Ordered<StoredDoc>>();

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
    return this.rows.get(id);
  }

  /** The ids of the stored rows a staged row or delete stands in for. */
  hidden(): string[] {
    return [...new Set([...this.rows.keys(), ...this.deleted])].filter(
      (id) => !this.inserted.has(id),
    );
  }

  /** The staged rows ascending by `fields`, which end in `_id`; the handle never changes after. */
  ordered(fields: readonly string[]): Ordered<StoredDoc> {
    const key = fields.join("\0");
    let order = this.orders.get(key);
    if (order === undefined) {
      order = new Ordered<StoredDoc>((left, right) => {
        for (const field of fields) {
          const order = Value.compare(fieldValue(left, field), fieldValue(right, field));
          if (order !== 0) return order;
        }
        return 0;
      });
      for (const row of this.rows.values()) order = order.insert(row);
      this.orders.set(key, order);
    }
    return order;
  }

  write(id: string, row: StoredDoc | undefined): void {
    const before = this.shadowing(id);
    const previous = this.rows.get(id);
    if (previous === row) return;
    for (const [key, order] of this.orders) {
      let next = previous === undefined ? order : order.delete(previous);
      if (row !== undefined) next = next.insert(row);
      this.orders.set(key, next);
    }
    if (row === undefined) this.rows.delete(id);
    else this.rows.set(id, row);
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

  private shadowing(id: string): boolean {
    return (this.rows.has(id) || this.deleted.has(id)) && !this.inserted.has(id);
  }
}
