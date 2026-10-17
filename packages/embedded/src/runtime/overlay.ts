import { fieldValue } from "../schema/field";
import type { StoredDoc } from "../storage/types";
import { Ordered } from "../lib/ordered";
import type { Journal } from "./journal";
import { Value } from "./value";

/** Where an overlay's rows come from: the run's staged row, and the stored row it stands in for. */
export interface OverlaySource {
  /** The row as the run staged it, `undefined` once deleted. */
  row(table: string, id: string): StoredDoc | undefined;
  /** The stored rows `ids` name, as the store held them before the run, one for each id. */
  bases(table: string, ids: readonly string[]): readonly (StoredDoc | undefined)[];
}

/** Which of an overlay's sets hold one row. */
interface Held {
  written: boolean;
  deleted: boolean;
  inserted: boolean;
  based: boolean;
}

/**
 * One table's rows a mutation has staged over the store, as its queries read them: which rows it
 * wrote, deleted and inserted, each row read back from the run that stages it the first time a
 * query reads it, and the rows kept in every order a query has asked for. An order is built the
 * first time a query reads it and kept in step with every later write, so a query costs a seek
 * and the rows it takes, never the table's staged rows.
 */
export class Overlay {
  readonly deleted = new Set<string>();
  /** Staged rows and deletions that hide a row the store may hold: a query reads past them. */
  shadows = 0;
  private readonly written = new Set<string>();
  private readonly inserted = new Set<string>();
  /** The stored rows a staged write or delete stands in for, read once a query asks. */
  private readonly based = new Set<string>();
  private readonly rows = new Map<string, StoredDoc>();
  private readonly orders = new Map<string, Ordered<StoredDoc>>();
  private readonly bases = new Map<string, StoredDoc>();
  private readonly baseOrders = new Map<string, Ordered<StoredDoc>>();

  constructor(
    private readonly table: string,
    private readonly source: OverlaySource,
    private readonly journal: Journal,
  ) {}

  get empty(): boolean {
    return this.written.size === 0 && this.deleted.size === 0;
  }

  has(id: string): boolean {
    return this.written.has(id);
  }

  /** Whether this mutation inserted the row `id`. */
  fresh(id: string): boolean {
    return this.inserted.has(id);
  }

  /** The stored rows the staged rows and deletes stand in for, ascending by `fields`. */
  shadowed(fields: readonly string[]): Ordered<StoredDoc> {
    const key = fields.join("\0");
    let order = this.baseOrders.get(key);
    if (order === undefined) {
      const unread = [...this.based].filter((id) => !this.bases.has(id));
      if (unread.length > 0)
        this.source.bases(this.table, unread).forEach((row, at) => {
          const id = unread[at];
          if (row !== undefined && id !== undefined) this.bases.set(id, row);
        });
      order = Overlay.order(fields);
      for (const id of this.based) {
        const row = this.bases.get(id);
        if (row !== undefined) order = order.insert(row);
      }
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
      for (const id of this.written) {
        const row = this.row(id);
        if (row !== undefined) order = order.insert(row);
      }
      this.orders.set(key, order);
    }
    return order;
  }

  /** Records a write of `id`: a stored row's first stands in for the row the store holds. */
  write(id: string): void {
    const inserted = this.inserted.has(id);
    this.set(id, {
      written: true,
      deleted: false,
      inserted,
      based: !inserted || this.based.has(id),
    });
  }

  /** Records a delete of `id`. */
  delete(id: string): void {
    const inserted = this.inserted.has(id);
    this.set(id, {
      written: false,
      deleted: true,
      inserted,
      based: !inserted || this.based.has(id),
    });
  }

  /** Records `id` as a row this mutation created, which no stored row stands behind. */
  insert(id: string): void {
    this.set(id, { ...this.held(id), inserted: true });
  }

  /**
   * Forgets every row read back and every order built: a nested call's rollback changed rows the
   * run staged, which the next query reads again.
   */
  reset(): void {
    this.rows.clear();
    this.orders.clear();
  }

  private held(id: string): Held {
    return {
      written: this.written.has(id),
      deleted: this.deleted.has(id),
      inserted: this.inserted.has(id),
      based: this.based.has(id),
    };
  }

  /** Puts `id` in the sets `next` names, its undo recorded, and its row in step in every order. */
  private set(id: string, next: Held): void {
    const previous = this.held(id);
    this.apply(id, next);
    this.journal.record(() => this.apply(id, previous));
    this.refresh(id);
  }

  private apply(id: string, held: Held): void {
    const before = this.shadowing(id);
    for (const [set, member] of [
      [this.written, held.written],
      [this.deleted, held.deleted],
      [this.inserted, held.inserted],
    ] as const)
      if (member) set.add(id);
      else set.delete(id);
    if (held.based !== this.based.has(id)) {
      if (held.based) this.based.add(id);
      else this.based.delete(id);
      this.rebase(id, held.based);
    }
    this.shadows += Number(this.shadowing(id)) - Number(before);
  }

  /** Keeps every built order of the stored rows in step with `id`'s joining or leaving them. */
  private rebase(id: string, based: boolean): void {
    if (this.baseOrders.size === 0) return;
    let row = this.bases.get(id);
    if (row === undefined && based) {
      [row] = this.source.bases(this.table, [id]);
      if (row !== undefined) this.bases.set(id, row);
    }
    if (row === undefined) return;
    for (const [key, order] of this.baseOrders)
      this.baseOrders.set(key, based ? order.insert(row) : order.delete(row));
  }

  private shadowing(id: string): boolean {
    return (this.written.has(id) || this.deleted.has(id)) && !this.inserted.has(id);
  }

  private row(id: string): StoredDoc | undefined {
    let row = this.rows.get(id);
    if (row === undefined && this.written.has(id)) {
      row = this.source.row(this.table, id);
      if (row !== undefined) this.rows.set(id, row);
    }
    return row;
  }

  /** Keeps every built order in step with `id` as the run now stages it. */
  private refresh(id: string): void {
    const previous = this.rows.get(id);
    this.rows.delete(id);
    if (this.orders.size === 0) return;
    const row = this.row(id);
    for (const [key, order] of this.orders) {
      let next = previous === undefined ? order : order.delete(previous);
      if (row !== undefined) next = next.insert(row);
      this.orders.set(key, next);
    }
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
}
