import { fits } from "../merge/limits";
import { inadmissible } from "../merge/inadmissible";
import { Fields } from "./merge/field";
import { rootKind } from "./merge/engine";
import { Projection } from "./merge/projection";
import { View } from "./merge/view";
import type { Doc, QueryCtx } from "./server";
import {
  MAX_MATERIALIZE_FIELDS,
  MAX_MATERIALIZE_ROWS,
  MAX_SOURCE_BYTES,
  MAX_SOURCE_EFFECTS,
} from "./bounds";
import { hostedError } from "../lib/error";

/** The current value of collaborative fields, read on the deployment for a hosted handler. */
export class Materialize {
  readonly #fields: Fields;

  constructor(private readonly ctx: QueryCtx) {
    this.#fields = new Fields(ctx);
  }

  /**
   * One field's value and what reading it spent of the row budget. A text reads its projection,
   * any other kind its arena's view, each with the unfolded tail, so it costs what renders; a field
   * neither can answer folds.
   */
  async #read(field: Doc<"fields">) {
    if (field.kind === "text") {
      const projection = await Projection.open(this.ctx, field);
      const value = await projection?.value();
      if (projection !== undefined && value !== undefined) {
        return { value, tail: projection.tail.effects, bytes: projection.tail.bytes };
      }
    } else {
      const view = await View.open(this.ctx, field);
      const value = await view?.value(rootKind(field.kind));
      if (view !== undefined && value !== undefined) {
        return { value, tail: view.tail.effects, bytes: view.tail.bytes };
      }
    }
    const folded = await this.#fields.fold(field);
    return { value: folded.engine.materialize(field.kind), tail: folded.tail, bytes: folded.bytes };
  }

  async read(rows: readonly { table: string; rowId: string; fields: readonly string[] }[]) {
    const requests = new Map<string, { table: string; rowId: string; fields: Set<string> }>();
    for (const row of rows) {
      const key = JSON.stringify([row.table, row.rowId]);
      const request = requests.get(key) ?? {
        table: row.table,
        rowId: row.rowId,
        fields: new Set(),
      };
      for (const field of row.fields) request.fields.add(field);
      requests.set(key, request);
    }
    if (requests.size > MAX_MATERIALIZE_ROWS)
      throw hostedError(
        "EMBEDDED_INVALID_ARGUMENT",
        "merge materialization exceeds its row bound.",
      );
    const requestedFields = [...requests.values()].reduce(
      (total, { fields }) => total + fields.size,
      0,
    );
    if (requestedFields > MAX_MATERIALIZE_FIELDS)
      throw hostedError(
        "EMBEDDED_INVALID_ARGUMENT",
        "merge materialization exceeds its field bound; fields count per row.",
      );
    // Every field is read at once and the row budget settled afterwards: a list result re-executes
    // on any listed row's change, and reading fields one after another would charge a round trip
    // per field to every re-execution. Each read is still bounded by the one-field caps.
    const materialized = await Promise.all(
      [...requests.values()].map(async (request) => {
        const held = await this.#fields.list(request.table, request.rowId);
        if (held === undefined)
          throw hostedError("EMBEDDED_INVARIANT", "merge materialization row has too many fields.");
        const fields = held.filter((field) => !field.detached && request.fields.has(field.field));
        const folded = await Promise.all(fields.map((field) => this.#read(field)));
        return { request, fields, folded };
      }),
    );
    let effects = MAX_SOURCE_EFFECTS;
    let bytes = MAX_SOURCE_BYTES;
    return materialized.map(({ request, fields, folded }) => {
      const values: Record<string, unknown> = {};
      for (const [index, field] of fields.entries()) {
        const entry = folded[index];
        if (entry === undefined) continue;
        effects -= entry.tail;
        bytes -= entry.bytes;
        if (effects < 0 || bytes < 0) {
          throw hostedError(
            "EMBEDDED_INVALID_ARGUMENT",
            "merge materialization exhausted its row budget across the requested fields; materialize fewer fields per read.",
          );
        }
        if (!fits(entry.value)) throw inadmissible("limitExceeded");
        values[field.field] = entry.value;
      }
      return { table: request.table, rowId: request.rowId, values };
    });
  }
}
