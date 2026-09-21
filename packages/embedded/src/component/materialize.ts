import { paginator } from "convex-helpers/server/pagination";
import { getDocumentSize } from "convex/values";

import { WIRE_BLOB_CHUNK_BYTES } from "../contract/generated";
import {
  MAX_MATERIALIZE_FIELDS,
  MAX_MATERIALIZE_ROWS,
  MAX_SOURCE_BYTES,
  MAX_SOURCE_CHECKPOINT_CHUNKS,
  MAX_SOURCE_EFFECTS,
} from "./bounds";
import { Blobs } from "./blob";
import { Checkpoints } from "./merge/checkpoint";
import { FieldEngine } from "./merge/engine";
import { Fields } from "./merge/field";
import schema from "./schema";
import type { Doc, QueryCtx } from "./server";

type Field = Doc<"fields">;
type Effect = Doc<"effects">;

const ROW_BYTES_EXHAUSTED =
  "merge materialization exhausted its row byte budget across the requested fields; materialize fewer fields per read.";
const ROW_EFFECTS_EXHAUSTED =
  "merge materialization exhausted its row effect budget across the requested fields; materialize fewer fields per read.";
const CHECKPOINT_BYTES_EXCEEDED =
  "merge materialization checkpoint bytes exceed their bound; a checkpoint cannot shrink, so read this field alone or reduce the stored value.";

/**
 * The current value of collaborative fields, read on the deployment for a hosted handler.
 *
 * One engine rather than one per field: it is reset before importing each field's causal base,
 * so the state it holds never outlives the field it was built for, and a read touching many
 * fields does not pay to stand a new engine up for each.
 */
export class Materialize {
  #engine: FieldEngine | undefined;
  readonly #checkpoints: Checkpoints;
  readonly #blobs: Blobs;

  constructor(private readonly ctx: QueryCtx) {
    this.#checkpoints = new Checkpoints(ctx);
    this.#blobs = new Blobs(ctx);
  }

  async read(rows: readonly { table: string; rowId: string; fields: readonly string[] }[]) {
    const requests = new Map<string, { table: string; rowId: string; fields: Set<string> }>();
    for (const row of rows) {
      const key = JSON.stringify([row.table, row.rowId]);
      const request = requests.get(key) ?? {
        table: row.table,
        rowId: row.rowId,
        fields: new Set<string>(),
      };
      for (const field of row.fields) request.fields.add(field);
      requests.set(key, request);
    }
    if (requests.size > MAX_MATERIALIZE_ROWS)
      throw new Error("merge materialization exceeds its row bound.");
    let requestedFields = 0;
    for (const request of requests.values()) requestedFields += request.fields.size;
    if (requestedFields > MAX_MATERIALIZE_FIELDS)
      throw new Error("merge materialization exceeds its field bound; fields count per row.");
    const ordered = [...requests.values()];
    const fields = new Fields(this.ctx);
    const listed = await Promise.allSettled(
      ordered.map((request) => fields.list(request.table, request.rowId)),
    );
    const resolved = listed.map((outcome) => {
      if (outcome.status === "rejected") throw outcome.reason;
      if (outcome.value === undefined)
        throw new Error("merge materialization row has too many fields.");
      return outcome.value;
    });
    // Every field is read at once and the row budget is settled afterwards: a list result
    // re-executes on any listed row's change, and reading its fields one after another would
    // charge a database round trip per field to every re-execution. Each read is still bounded
    // by the one-field caps, so the budget's refusals hold; only the order they are found in
    // differs.
    const materialized = await Promise.all(
      resolved.map(async (rows, index) => {
        const request = ordered[index];
        if (request === undefined) throw new Error("merge materialization lost a request.");
        const held = rows.filter((field) => !field.detached && request.fields.has(field.field));
        const entries = await Promise.all(held.map((field) => this.#field(field)));
        return { request, fields: held.map((field, at) => [field, entries[at]] as const) };
      }),
    );
    let remainingEffects = MAX_SOURCE_EFFECTS;
    let remainingBytes = MAX_SOURCE_BYTES;
    let remainingReadBytes = MAX_SOURCE_BYTES;
    const result: Array<{ table: string; rowId: string; values: Record<string, unknown> }> = [];
    for (const { request, fields } of materialized) {
      const values: Record<string, unknown> = {};
      for (const [field, entry] of fields) {
        if (entry === undefined) continue;
        remainingEffects -= entry.effects;
        remainingBytes -= entry.bytes;
        remainingReadBytes -= entry.readBytes;
        if (remainingEffects < 0) throw new Error(ROW_EFFECTS_EXHAUSTED);
        if (remainingBytes < 0 || remainingReadBytes < 0) throw new Error(ROW_BYTES_EXHAUSTED);
        values[field.field] = entry.value;
      }
      result.push({ table: request.table, rowId: request.rowId, values });
    }
    return result;
  }

  async #field(
    field: Field,
    effectBudget = MAX_SOURCE_EFFECTS,
    byteBudget = MAX_SOURCE_BYTES,
    readBudget = MAX_SOURCE_BYTES,
  ): Promise<{ value: unknown; bytes: number; readBytes: number; effects: number }> {
    const sources: ArrayBuffer[] = [];
    const checkpoint = await this.#checkpoints.read(field);
    const blobId = checkpoint?.blobId;
    if (blobId) {
      const chunkBudget = Math.min(
        MAX_SOURCE_CHECKPOINT_CHUNKS,
        Math.ceil(Math.min(byteBudget, readBudget) / WIRE_BLOB_CHUNK_BYTES),
      );
      const chunks = await this.#blobs.chunks(blobId, chunkBudget);
      if (chunks === undefined)
        throw new Error(
          chunkBudget === MAX_SOURCE_CHECKPOINT_CHUNKS
            ? "merge materialization checkpoint exceeds its byte bound; a checkpoint cannot shrink, so read this field alone or reduce the stored value."
            : "merge materialization exhausted its row byte budget before this field's checkpoint; materialize fewer fields per read.",
        );
      sources.push(Blobs.join(chunks));
    }
    const checkpointBytes = sources.reduce((total, source) => total + source.byteLength, 0);
    const whole = byteBudget === MAX_SOURCE_BYTES && readBudget === MAX_SOURCE_BYTES;
    const byteError =
      checkpointBytes > byteBudget
        ? CHECKPOINT_BYTES_EXCEEDED
        : whole
          ? "merge materialization bytes exceed their bound for one field."
          : ROW_BYTES_EXHAUSTED;
    if (checkpointBytes > byteBudget || checkpointBytes > readBudget) throw new Error(byteError);
    const tail = await this.#tail(
      field,
      checkpoint?.throughCursor,
      effectBudget,
      byteBudget - checkpointBytes,
      readBudget - checkpointBytes,
      byteError,
    );
    if (tail.effects.length > effectBudget)
      throw new Error(
        effectBudget === MAX_SOURCE_EFFECTS
          ? "merge materialization exceeds its effect bound for one field."
          : ROW_EFFECTS_EXHAUSTED,
      );
    sources.push(
      ...tail.effects
        .filter((effect) => effect.state === "applied" && effect.appendCursor !== undefined)
        .map((effect) => effect.bytes),
    );
    const bytes = sources.reduce((total, source) => total + source.byteLength, 0);
    if (bytes > byteBudget) {
      throw new Error(
        checkpointBytes > byteBudget
          ? CHECKPOINT_BYTES_EXCEEDED
          : byteBudget === MAX_SOURCE_BYTES
            ? "merge materialization bytes exceed their bound for one field."
            : ROW_BYTES_EXHAUSTED,
      );
    }
    const engine = (this.#engine ??= new FieldEngine());
    engine.reset();
    sources.forEach((source, index) =>
      index === 0 && checkpointBytes > 0
        ? engine.importCheckpoint(source, this.#checkpoints.clock(checkpoint))
        : engine.import(source),
    );
    return {
      value: engine.materialize(field.kind),
      bytes,
      readBytes: checkpointBytes + tail.readBytes,
      effects: tail.effects.length,
    };
  }

  async #tail(
    field: Field,
    throughCursor: bigint | undefined,
    effectBudget: number,
    byteBudget: number,
    readBudget: number,
    byteError: string,
  ): Promise<{ effects: Effect[]; readBytes: number }> {
    const page = await paginator(this.ctx.db, schema)
      .query("effects")
      .withIndex("by_fieldid_and_epoch_and_appendcursor", (q) =>
        throughCursor === undefined
          ? q.eq("fieldId", field._id).eq("epoch", field.epoch)
          : q.eq("fieldId", field._id).eq("epoch", field.epoch).gt("appendCursor", throughCursor),
      )
      .paginate({
        numItems: effectBudget + 1,
        maximumBytesRead: readBudget,
        cursor: null,
      });
    const readBytes = page.page.reduce((total, effect) => total + getDocumentSize(effect), 0);
    if (page.pageStatus === "SplitRequired") throw new Error(byteError);
    let importedBytes = 0;
    for (const effect of page.page) {
      if (effect.state === "applied" && effect.appendCursor !== undefined) {
        importedBytes += effect.bytes.byteLength;
        if (importedBytes > byteBudget) throw new Error(byteError);
      }
    }
    return { effects: page.page, readBytes };
  }
}
