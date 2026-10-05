import { fits } from "../merge/limits";
import type { Context } from "../merge/clock";
import type { Frame } from "../merge/frame";
import { Arena } from "./merge/arena";
import { inadmissible } from "../merge/inadmissible";
import { Fields, type Tail } from "./merge/field";
import { FieldEngine, rootKind, type MergeKind } from "./merge/engine";
import { rich } from "../merge/shape";
import { Projection } from "./merge/projection";
import { View } from "./merge/view";
import { Materialized } from "../merge/materialize";
import { ROOT } from "../merge/frame";
import { unhex } from "../merge/identity";
import type { Placed } from "./merge/admission";
import type { Doc, QueryCtx } from "./server";
import {
  MAX_MATERIALIZE_FIELDS,
  MAX_MATERIALIZE_ROWS,
  MAX_SOURCE_BYTES,
  MAX_SOURCE_EFFECTS,
} from "./bounds";
import { hostedError } from "../lib/error";

/**
 * Frames read on top of a field's tail: placed as admission placed them, or, without
 * placements, a lone frame resolved against the field.
 */
interface Extra {
  readonly frames: readonly Frame[];
  readonly placed?: readonly Placed[];
}

/** The current value of collaborative fields, read on the deployment for a hosted handler. */
export class Materialize {
  readonly #fields: Fields;

  constructor(private readonly ctx: QueryCtx) {
    this.#fields = new Fields(ctx);
  }

  /**
   * One field's value and what reading it spent of the row budget. A plain text reads its
   * projection, and every field its arena's view, each with the unfolded tail, so it costs what
   * renders; neither ever folds the field's history.
   */
  async #read(field: Doc<"fields">, extra?: Extra, shape?: unknown, structured = false) {
    const tail = extra === undefined ? undefined : await this.#extended(field, extra);
    // A projection renders a text's characters; its marks are the view's.
    if (field.kind === "text" && !rich(shape) && !structured) {
      const projection = await Projection.open(this.ctx, field, tail);
      const value = await projection?.value();
      if (projection !== undefined && value !== undefined) {
        return { value, tail: projection.tail.effects, bytes: projection.tail.bytes };
      }
    }
    const view = await View.open(this.ctx, field, tail);
    // A mutation that writes a document diffs it against this same structure, so it is built once.
    const structure = structured ? await view?.structured(rootKind(field.kind)) : undefined;
    const value =
      structure === undefined
        ? await view?.value(rootKind(field.kind), shape)
        : new Materialized(structure.table).project(ROOT, shape);
    if (view === undefined || value === undefined)
      throw hostedError("EMBEDDED_INVARIANT", "A field's arena cannot render its value.");
    return {
      value,
      tail: view.tail.effects,
      bytes: view.tail.bytes,
      ...(structure === undefined
        ? {}
        : {
            structure: {
              ...structure,
              lineage: unhex(await this.#fields.canonical(field)).slice().buffer,
            },
          }),
    };
  }

  /**
   * The field's tail with `extra`'s frames placed last: at the heights admission placed them, or
   * a lone frame at the height its context gives it.
   */
  async #extended(field: Doc<"fields">, extra: Extra): Promise<Tail> {
    const tail = await this.#fields.tail(field);
    const heights = new Map(tail.heights);
    const contexts = new Map(tail.contexts);
    const frames = [...tail.frames];
    for (const frame of extra.frames) {
      let placed: { readonly height: bigint; readonly context: Context } | undefined;
      if (extra.placed === undefined) placed = await new Arena(this.ctx).resolved(field, frame);
      else placed = extra.placed.find(({ groupId }) => groupId === frame.group.id);
      if (placed === undefined) continue;
      heights.set(frame.group.id, placed.height);
      contexts.set(frame.group.id, placed.context);
      frames.push(frame);
    }
    return { ...tail, frames, heights, contexts };
  }

  /**
   * The value `field` reads as once `frames` land at the placements admission gave them: what
   * an append is measured by when the field's slot rows cannot bound it.
   */
  async placed(
    field: Doc<"fields">,
    frames: readonly Frame[],
    placed: readonly Placed[],
  ): Promise<unknown> {
    return (await this.#read(field, { frames, placed })).value;
  }

  /**
   * The value `field` reads as with `frame` placed on it, unplaced: what a mutation that edited
   * the field reads of it before it commits. `null` is a field no group has reached yet.
   */
  async preview(field: Doc<"fields"> | null, kind: MergeKind, frame: Frame): Promise<unknown> {
    let value: unknown;
    if (field === null) {
      const engine = new FieldEngine(frame.lineage);
      engine.import(frame.bytes.slice().buffer, kind);
      value = engine.materialize(kind);
    } else value = (await this.#read(field, { frames: [frame] })).value;
    if (!fits(value)) throw inadmissible("limitExceeded");
    return value;
  }

  async read(
    rows: readonly {
      table: string;
      rowId: string;
      fields: readonly string[];
      shapes?: Readonly<Record<string, unknown>>;
      structured?: readonly string[];
    }[],
  ) {
    const requests = new Map<
      string,
      {
        table: string;
        rowId: string;
        fields: Set<string>;
        shapes: Readonly<Record<string, unknown>> | undefined;
        structured: Set<string>;
      }
    >();
    for (const row of rows) {
      const key = JSON.stringify([row.table, row.rowId]);
      const request = requests.get(key) ?? {
        table: row.table,
        rowId: row.rowId,
        fields: new Set(),
        shapes: row.shapes,
        structured: new Set<string>(),
      };
      for (const field of row.fields) request.fields.add(field);
      for (const field of row.structured ?? []) request.structured.add(field);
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
        const folded = await Promise.all(
          fields.map((field) =>
            this.#read(
              field,
              undefined,
              request.shapes?.[field.field],
              request.structured.has(field.field),
            ),
          ),
        );
        return { request, fields, folded };
      }),
    );
    let effects = MAX_SOURCE_EFFECTS;
    let bytes = MAX_SOURCE_BYTES;
    return materialized.map(({ request, fields, folded }) => {
      const values: Record<string, unknown> = {};
      const structures: Record<string, unknown> = {};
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
        if (entry.structure !== undefined) structures[field.field] = entry.structure;
      }
      return {
        table: request.table,
        rowId: request.rowId,
        values,
        ...(Object.keys(structures).length === 0 ? {} : { structures }),
      };
    });
  }
}
