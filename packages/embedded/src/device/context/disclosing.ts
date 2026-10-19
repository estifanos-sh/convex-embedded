import { Disclosure, type Declared, type Rows } from "../../schema/disclosure";
import { record } from "../../lib/record";
import { Op, type Port } from "./port";

/**
 * What a query's rows disclose (`docs/laws/disclosure.md`): each row the handler receives holds
 * its collaborative fields as accessors that build them from the core on first read, so a field
 * no run reads is never built and an edit of it never runs the query again.
 */
export class Disclosing {
  readonly #disclosure: Disclosure;
  readonly #declared: Map<string, readonly Declared[]>;

  constructor(port: Port, declared: Map<string, readonly Declared[]>) {
    this.#declared = declared;
    const rows: Rows = {
      read: (table, at, fields) => {
        const built = port.sync(Op.built, { table, at, fields });
        return Array.isArray(built) ? built.map((row) => record(row) ?? {}) : [];
      },
      held: (table, ids, fields) => {
        const flags = port.sync(Op.held, { table, ids, fields });
        return Array.isArray(flags) ? flags.map((flag) => flag === true) : [];
      },
      disclose: (table, field) => {
        port.sync(Op.disclose, { table, field });
      },
    };
    this.#disclosure = new Disclosure(new Map(), rows);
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

  /** `rows` of `table` as the handler receives them, their held fields asked of the core at once. */
  rows(table: string, rows: readonly unknown[]): unknown[] {
    const declared = this.#declared.get(table);
    if (declared === undefined || declared.length === 0) return [...rows];
    const documents = rows.filter(
      (row): row is Record<string, unknown> => record(row) !== undefined,
    );
    this.#disclosure.holding(table, documents, declared);
    const handed: object[] = [];
    return rows.map((row) => {
      const document = record(row);
      return document === undefined
        ? row
        : this.#disclosure.watch(table, document, declared, handed);
    });
  }

  /** The result as the handler's caller receives it. */
  settled(value: unknown): unknown {
    return this.#disclosure.settled(value);
  }

  /** The table a row's id was minted for. */
  static table(id: unknown): string | undefined {
    if (typeof id !== "string") return undefined;
    const at = id.indexOf("|");
    return at > 0 ? id.slice(0, at) : undefined;
  }
}
