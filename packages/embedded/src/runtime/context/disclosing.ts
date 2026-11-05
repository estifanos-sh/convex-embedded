import { Disclosure, type Declared, type Rows } from "../../schema/disclosure";
import { record } from "../../lib/record";
import { Op, type Port } from "./port";
import type { Accessors, Lazy } from "../../../../../docs/spec/fields/disclosure.yaml";

/**
 * What a query's rows disclose ({@link Accessors}, {@link Lazy}): each row the handler receives holds
 * its collaborative fields as accessors recording the first read, so an edit of a field no run
 * reads never runs the query again.
 */
export class Disclosing {
  readonly #disclosure: Disclosure;
  readonly #declared: Map<string, readonly Declared[]>;
  /** A mutation's: only a row a page stripped a field of holds accessors. */
  readonly #stripped: boolean;

  constructor(port: Port, declared: Map<string, readonly Declared[]>, stripped: boolean) {
    this.#declared = declared;
    this.#stripped = stripped;
    const rows: Rows = {
      read: (table, ids, times, fields, reader) => {
        const built = record(
          port.sync(Op.built, {
            table,
            ids,
            times,
            fields,
            ...(reader === undefined ? {} : { read: reader }),
          }),
        );
        const values = new Map<string, unknown>();
        const at = Array.isArray(built?.at) ? built.at : [];
        const held = Array.isArray(built?.values) ? built.values : [];
        for (let index = 0; index < at.length; index += 1) {
          const id = ids[Number(at[index])];
          if (id !== undefined) values.set(id, held[index]);
        }
        const pending = new Set<string>();
        for (const index of Array.isArray(built?.pending) ? built.pending : []) {
          const id = ids[Number(index)];
          if (id !== undefined) pending.add(id);
        }
        return { values, pending };
      },
      disclose: (table, field) => {
        port.sync(Op.disclose, { table, field });
      },
    };
    this.#disclosure = new Disclosure(rows);
  }

  /** The collaborative fields every table declares, which the core answers once. */
  static declared(port: Port): Map<string, readonly Declared[]> {
    const out = new Map<string, readonly Declared[]>();
    for (const [table, fields] of Object.entries(record(port.sync(Op.tables, {})) ?? {})) {
      if (!Array.isArray(fields)) continue;
      out.set(
        table,
        fields.flatMap((entry): Declared[] => {
          const field = record(entry);
          return typeof field?.field === "string"
            ? [{ field: field.field, optional: field.optional === true }]
            : [];
        }),
      );
    }
    return out;
  }

  /**
   * `rows`, one read's, as the handler receives them, in place: each collaborative key the core
   * answered `unbuilt` built in all of them on its first read.
   */
  rows<T>(table: string, rows: T[], unbuilt: unknown): T[] {
    const declared = this.#declared.get(table);
    const flags = Array.isArray(unbuilt) ? unbuilt : [];
    if (declared === undefined || (this.#stripped && !flags.includes(true))) return rows;
    this.#disclosure.watch(table, rows, declared, flags);
    return rows;
  }

  /** Ends the run: its rows no longer reach each other through their accessors. */
  close(): void {
    this.#disclosure.close();
  }
}
