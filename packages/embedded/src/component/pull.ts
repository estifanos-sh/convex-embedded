import type { Infer } from "convex/values";

import { hostedError } from "../lib/error";
import { currentRuntime } from "../contract/wire";
import { hashDocument } from "../lib/hash";
import { Blobs } from "./blob";
import { Effects, LISTED_TAIL } from "./merge/effect";
import { Fields } from "./merge/field";
import type { pullMergeValidator, rowInputValidator } from "./model";
import type { Id, QueryCtx } from "./server";
import { MAX_MERGE_FIELDS_PER_ROW, MAX_ROWS } from "./bounds";

type Runtime = Parameters<typeof currentRuntime>[0];
type Row = Infer<typeof rowInputValidator>;
type Manifest = Infer<typeof pullMergeValidator>;
type FieldRequest = { table: string; rowId: string; field: string };

const MAX_PULL_MERGE_PAYLOADS = 512;
const MAX_PULL_CHECKPOINT_CHUNKS = 16;

/** What a replica pulls: a query's rows with their fields' manifests, and the history behind them. */
export class Pull {
  readonly #fields: Fields;
  readonly #effects: Effects;

  constructor(private readonly ctx: QueryCtx) {
    this.#fields = new Fields(ctx);
    this.#effects = new Effects(ctx);
  }

  async read(runtime: Runtime, rows: readonly Row[]) {
    if (rows.length > MAX_ROWS)
      throw hostedError(
        "EMBEDDED_INVALID_ARGUMENT",
        "Embedded pull exceeds its bounded row window.",
      );
    currentRuntime(runtime);
    const key = (row: { table: string; rowId: string }) => `${row.table} ${row.rowId}`;
    const current = new Map(rows.map((row) => [key(row), row]));
    const members = [...current.values()]
      .map(({ table, rowId }) => ({ table, rowId }))
      .sort((left, right) => (key(left) < key(right) ? -1 : key(left) > key(right) ? 1 : 0));
    const rowsHeld = [...current.values()];
    const lineages = await this.#fields.lineageOf(
      rowsHeld.map(({ table, rowId }) => ({ table, id: rowId })),
    );
    const changes = await Promise.all(
      rowsHeld.map(async (row, index) => {
        const lineage = lineages[index];
        return {
          op: "put" as const,
          table: row.table,
          rowId: row.rowId,
          fields: row.fields,
          plainHash: await hashDocument(row.fields, row.mergeFields),
          ...(lineage === undefined || lineage === row.rowId ? {} : { lineage }),
        };
      }),
    );
    return { members, changes, merge: await this.#merge(rows) };
  }

  /** One page of a field's log past `cursor`, or `stale` when the field is gone or collected there. */
  async causal(request: FieldRequest & { cursor: string | null }) {
    const field = await this.#fields.read(request);
    if (!field || field.detached) return { kind: "stale" as const };
    // A read from below what collection took would miss the log it reads; the replica installs
    // the field's state image instead.
    const after = this.#cursor(request.cursor);
    const floor = await this.ctx.db
      .query("floors")
      .withIndex("by_fieldid", (q) => q.eq("fieldId", field._id))
      .unique();
    if (floor !== null && (after === undefined || after < floor.through))
      return { kind: "stale" as const };
    return await this.#effects.page(field, after, MAX_PULL_MERGE_PAYLOADS);
  }

  /**
   * A state image's chunks, then the effects past its cut: `cursor` names where the read is in
   * that sequence, and `null` starts it. The image is named by its blob, which never changes;
   * `stale` when it or its field has moved on.
   */
  async checkpoint(request: FieldRequest & { checkpointId: Id<"blobs">; cursor: string | null }) {
    const field = await this.#fields.read(request);
    if (!field || field.detached) return { kind: "stale" as const };
    const image = this.ctx.db.normalizeId("blobs", request.checkpointId);
    const checkpoint =
      image === null
        ? null
        : await this.ctx.db
            .query("checkpoints")
            .withIndex("by_imageblobid", (q) => q.eq("imageBlobId", image))
            .first();
    const manifest = checkpoint === null ? undefined : Fields.manifest(checkpoint);
    if (image === null || !checkpoint || field._id !== checkpoint.fieldId || !manifest)
      return { kind: "stale" as const };
    const cursor = request.cursor ?? "chunks:0";
    if (cursor.startsWith("chunks:")) {
      const ordinal = Number(cursor.slice("chunks:".length));
      if (!Number.isSafeInteger(ordinal) || ordinal < 0)
        throw hostedError("EMBEDDED_INVALID_ARGUMENT", "merge checkpoint chunk cursor is invalid.");
      const blob = await this.ctx.db.get("blobs", image);
      if (blob === null) return { kind: "stale" as const };
      const page = await new Blobs(this.ctx).slice(
        blob,
        ordinal,
        ordinal + MAX_PULL_CHECKPOINT_CHUNKS + 1,
      );
      const chunks = page.slice(0, MAX_PULL_CHECKPOINT_CHUNKS);
      // Collection deletes a blob's row before any of its chunks, over as many slices as it
      // takes, so a slice that stops at a missing chunk is partly collected and reads as stale,
      // never torn.
      if (
        chunks.length !== Math.min(MAX_PULL_CHECKPOINT_CHUNKS, blob.chunks - ordinal) ||
        chunks.some((chunk, index) => chunk.ordinal !== ordinal + index)
      )
        return { kind: "stale" as const };
      return {
        checkpoint: manifest,
        chunks: chunks.map(({ ordinal, bytes, hash }) => ({ ordinal, bytes, hash })),
        effects: [],
        continueCursor:
          page.length > chunks.length
            ? `chunks:${ordinal + chunks.length}`
            : `effects:${manifest.throughCursor ?? ""}`,
        isDone: false,
      };
    }
    const after = cursor.startsWith("effects:") ? cursor.slice("effects:".length) : cursor;
    const floor = after === "" ? checkpoint.image?.through : this.#cursor(after);
    return {
      checkpoint: manifest,
      chunks: [],
      ...(await this.#effects.page(
        field,
        floor,
        MAX_PULL_MERGE_PAYLOADS,
        checkpoint.image ?? null,
      )),
    };
  }

  #cursor(cursor: string | null): bigint | undefined {
    if (cursor === null) return undefined;
    const parsed = Effects.decode(cursor);
    if (parsed === undefined)
      throw hostedError("EMBEDDED_INVALID_ARGUMENT", "merge cursor is not a commit timestamp.");
    return parsed;
  }

  /**
   * Each row's field manifests. A field the query did not disclose is `lazy`: it names the
   * field's kind so a replica can hold the field, and carries neither its checkpoint,
   * its live cursor, nor its recent effects.
   */
  async #merge(rows: readonly Row[]): Promise<Manifest[]> {
    if (rows.some((row) => row.mergeKinds.length !== row.mergeFields.length)) {
      throw hostedError(
        "EMBEDDED_INVALID_ARGUMENT",
        "Embedded pull rows must name one kind per merge field.",
      );
    }
    if (rows.some((row) => row.mergeFields.length > MAX_MERGE_FIELDS_PER_ROW)) {
      throw hostedError(
        "EMBEDDED_INVALID_ARGUMENT",
        `Embedded pull accepts at most ${MAX_MERGE_FIELDS_PER_ROW} merge fields per row.`,
      );
    }
    const manifests = await Promise.all(
      rows.flatMap((row) =>
        row.mergeFields.map(async (fieldName, index): Promise<Manifest | undefined> => {
          const field = await this.#fields.read({ ...row, field: fieldName });
          if (field?.detached) return undefined;
          if (!field) {
            // A field with no history still has a canonical lineage, and a replica that writes it
            // first must author under that key: a row a replica inserted is not canonical under
            // the final key a puller would otherwise derive.
            const at = { table: row.table, rowId: row.rowId, field: fieldName };
            const kind = row.mergeKinds[index];
            if (kind === undefined || (await this.#fields.recorded(at))) return undefined;
            const lineage = await this.#fields.canonical(at);
            const final = await this.#fields.final(at);
            return lineage === final ? undefined : { ...at, kind, lineage };
          }
          const address = {
            table: field.table,
            rowId: field.rowId,
            field: field.field,
            kind: field.kind,
            lineage: await this.#fields.canonical(field),
          };
          if (row.disclosedFields !== undefined && !row.disclosedFields.includes(fieldName)) {
            return { ...address, lazy: true };
          }
          const checkpoint = await this.#fields.checkpoint(field);
          // A replica stands on the field's state image, or on nothing and reads the log whole;
          // the recent window follows the newest fold either way, and a replica behind it
          // fetches the rest causally.
          const manifest = Fields.manifest(checkpoint);
          const tail = await this.#effects.whole(
            field,
            checkpoint?.throughCursor,
            LISTED_TAIL,
            checkpoint?.image ?? null,
          );
          return {
            ...address,
            ...(manifest === undefined ? {} : { checkpoint: manifest }),
            ...tail,
          };
        }),
      ),
    );
    return manifests.filter((manifest) => manifest !== undefined);
  }
}
