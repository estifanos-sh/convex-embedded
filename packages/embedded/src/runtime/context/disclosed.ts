import { Disclosure, type Rows } from "../../schema/disclosure";
import { Layout } from "../../schema/layout";
import { record } from "../../lib/record";
import { Op, type Port } from "./port";
import type { Accessors, Lazy } from "../../../../../docs/spec/fields/disclosure.yaml";

/** {@link Accessors} {@link Lazy} */
export class Disclosed {
  readonly #disclosure: Disclosure;
  readonly #declared: ReadonlyMap<string, Layout>;
  /** {@link Accessors} {@link Lazy} */
  readonly #lacking: boolean;

  constructor(port: Port, declared: ReadonlyMap<string, Layout>, lacking: boolean) {
    this.#declared = declared;
    this.#lacking = lacking;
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

  /** {@link Accessors} {@link Lazy} */
  static declared(port: Port): Map<string, Layout> {
    const out = new Map<string, Layout>();
    for (const [table, fields] of Object.entries(record(port.sync(Op.tables, {})) ?? {})) {
      if (!Array.isArray(fields)) continue;
      out.set(
        table,
        new Layout(
          fields.flatMap((entry) => {
            const field = record(entry);
            return typeof field?.field === "string"
              ? [{ field: field.field, optional: field.optional === true }]
              : [];
          }),
        ),
      );
    }
    return out;
  }

  /** {@link Accessors} {@link Lazy} */
  rows<T>(table: string, rows: T[], unbuilt: unknown): T[] {
    const layout = this.#declared.get(table);
    const flags = Array.isArray(unbuilt) ? unbuilt : [];
    if (layout === undefined || (this.#lacking && !flags.includes(true))) return rows;
    this.#disclosure.watch(table, rows, layout, flags);
    return rows;
  }

  /** {@link Accessors} {@link Lazy} */
  close(): void {
    this.#disclosure.close();
  }
}
