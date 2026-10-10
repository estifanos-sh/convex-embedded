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
import type { Placed } from "./merge/admission";
import type { Doc, QueryCtx } from "./server";
import { MAX_MATERIALIZE_FIELDS, MAX_MATERIALIZE_ROWS } from "./bounds";
import { hostedError } from "../lib/error";
import { Addresses } from "../lib/address";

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

  constructor(
    private readonly ctx: QueryCtx,
    private readonly arena = new Arena(ctx),
  ) {
    this.#fields = new Fields(ctx, arena);
  }

  /**
   * One field's value. A plain text reads its
   * projection, and every field its arena's view, each with the unfolded tail, so it costs what
   * renders; neither ever folds the field's history.
   */
  async #read(field: Doc<"fields">, extra?: Extra, shape?: unknown) {
    const tail = extra === undefined ? undefined : await this.#extended(field, extra);
    // A projection renders a text's characters; its marks are the view's.
    if (field.kind === "text" && !rich(shape)) {
      const projection = await Projection.open(this.ctx, field, tail, this.arena);
      const value = await projection?.value();
      if (projection === undefined || value === undefined)
        throw hostedError("EMBEDDED_INVARIANT", "A field's order cannot render its text.");
      return value;
    }
    const view = await View.open(this.ctx, field, tail, this.arena);
    const value = await view?.value(rootKind(field.kind), shape);
    if (view === undefined || value === undefined)
      throw hostedError("EMBEDDED_INVARIANT", "A field's arena cannot render its value.");
    return value;
  }

  /**
   * The field's tail with `extra`'s frames placed last: at the heights admission placed them, or
   * a lone frame at the height its context gives it.
   */
  async #extended(field: Doc<"fields">, extra: Extra): Promise<Tail> {
    const heights = new Map<string, bigint>();
    const contexts = new Map<string, Context>();
    const frames: Frame[] = [];
    const admitted = new Map<string, { readonly height: bigint; readonly context: Context }>();
    for (const each of extra.placed ?? [])
      if (!admitted.has(each.groupId)) admitted.set(each.groupId, each);
    for (const frame of extra.frames) {
      let placed: { readonly height: bigint; readonly context: Context } | undefined;
      if (extra.placed === undefined) placed = await this.arena.resolved(field, frame);
      else placed = admitted.get(frame.group.id);
      if (placed === undefined) continue;
      heights.set(frame.group.id, placed.height);
      contexts.set(frame.group.id, placed.context);
      frames.push(frame);
    }
    return { checkpoint: await this.#fields.checkpoint(field), frames, heights, contexts };
  }

  /**
   * The value `field` reads as once `frames` land at the placements admission gave them: what
   * an append is measured by when the field's tallies cannot bound it.
   */
  async placed(
    field: Doc<"fields">,
    frames: readonly Frame[],
    placed: readonly Placed[],
  ): Promise<unknown> {
    return await this.#read(field, { frames, placed });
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
    } else value = await this.#read(field, { frames: [frame] });
    if (!fits(value)) throw inadmissible("limitExceeded");
    return value;
  }

  async read(
    rows: readonly {
      table: string;
      rowId: string;
      fields: readonly string[];
      shapes?: Readonly<Record<string, unknown>>;
    }[],
  ) {
    const addresses = new Addresses();
    const requests = new Map<
      number,
      {
        table: string;
        rowId: string;
        fields: Set<string>;
        shapes: Readonly<Record<string, unknown>> | undefined;
      }
    >();
    for (const row of rows) {
      const key = addresses.get(row.table, row.rowId);
      const request = requests.get(key) ?? {
        table: row.table,
        rowId: row.rowId,
        fields: new Set(),
        shapes: row.shapes,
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
    // Every field is read at once: a list result re-executes on any listed row's change, and
    // reading fields one after another would charge a round trip per field to every re-execution.
    const materialized = await Promise.all(
      [...requests.values()].map(async (request) => {
        const held = await this.#fields.list(request.table, request.rowId);
        const fields = held.filter((field) => !field.detached && request.fields.has(field.field));
        const folded = await Promise.all(
          fields.map((field) => this.#read(field, undefined, request.shapes?.[field.field])),
        );
        return { request, fields, folded };
      }),
    );
    return materialized.map(({ request, fields, folded }) => {
      const values: Record<string, unknown> = {};
      for (const [index, field] of fields.entries()) {
        const value = folded[index];
        if (!fits(value)) throw inadmissible("limitExceeded");
        values[field.field] = value;
      }
      return { table: request.table, rowId: request.rowId, values };
    });
  }
}
