import type { PaginationOptions } from "convex/server";

import type { internal } from "./_generated/api";
import { errorMessage, hostedError } from "../lib/error";
import { Reference } from "../lib/reference";
import { bytesHash, hashValue } from "../lib/hash";
import { inadmissible } from "../merge/inadmissible";
import { ADMISSION_CODES, Refusal } from "../merge/refusal";
import type { Frame } from "../merge/frame";
import { unhex } from "../merge/identity";
import { pagination } from "../merge/wire";
import { Blobs } from "./blob";
import { Retention } from "./retention";
import { Effects } from "./merge/effect";
import { FieldEngine, Update, type MergeKind } from "./merge/engine";
import { Fields } from "./merge/field";
import { knownOf } from "./merge/history";
import type { Doc, MutationCtx, QueryCtx } from "./server";
import { MAX_MERGE_FIELDS_PER_ROW, MAX_ROWS } from "./bounds";
import { RevisionCursor } from "./cursor";
import { read as readTime } from "./time";

type Revision = Doc<"revisions">;
type Origin = Revision["origin"];
type Snapshot = { field: string; kind: MergeKind; bytes: ArrayBuffer; hash: string };
type Where = { table: string; rowId: string };

/**
 * Who holds a row's collaborative fields. The deployment's component proves each restored group
 * against its own admitted history and republishes the field. A replica's fields live in its native
 * store: its runtime folds every snapshot the replica retains from that store, applies the ones it
 * restores there itself, and the deployment proves the restore again when it replays.
 */
export type Holder = "component" | "replica";

const MAX_DELETE = 1024;
const MAX_LINEAGE = 256;

// By name rather than through `internal`, whose value import is `convex/server`'s API proxy:
// a replica runs this module in the browser.
const FAN = Reference.make<typeof internal.rows.fan>("rows:fan");
const REMOVE_PASS = Reference.make<typeof internal.rev.removePass>("rev:removePass");

/**
 * The revisions table as a replica's store names it: a page that reads a row's revisions
 * discloses them as rows of this table, so a replica holds them as it holds the application's.
 */
export const REPLICA_TABLE = "__e_revisions";

/**
 * The retained revisions of the application's rows: each a plain value or a deletion, with a
 * snapshot of every collaborative field the row held when it was taken.
 */
export class Revisions<Ctx extends QueryCtx = QueryCtx> {
  constructor(
    private readonly ctx: Ctx,
    private readonly holder: Holder = "component",
  ) {}

  /**
   * The topic every revision of one row is held under: a page that reads any of them is dirtied
   * by any revision of the row written, restored or removed.
   */
  static subject(table: string, rowId: string): string {
    return JSON.stringify([table, rowId]);
  }

  async get(table: string, rowId: string, revId: string, disclose = false) {
    const row = await this.#read(table, rowId, revId);
    return row ? await this.#value(row, disclose) : null;
  }

  async list(where: Where, paginationOpts: PaginationOptions, disclose = false) {
    try {
      pagination(paginationOpts);
    } catch (error) {
      // Convex redacts an untyped error thrown on the deployment to "Server Error".
      throw hostedError("EMBEDDED_INVALID_ARGUMENT", errorMessage(error));
    }
    const page = await this.#page(where, paginationOpts);
    return {
      page: await Promise.all(page.page.map((row) => this.#value(row, disclose))),
      isDone: page.isDone,
      continueCursor: page.continueCursor,
    };
  }

  /** The snapshots a restore of this revision would write, with their bytes. */
  async snapshots(table: string, rowId: string, revId: string): Promise<Snapshot[]> {
    const row = await this.#read(table, rowId, revId);
    if (!row) throw hostedError("EMBEDDED_INVALID_ARGUMENT", "Revision not found.");
    const blobs = new Blobs(this.ctx);
    const linked = await Promise.all(
      (await this.#links(row.revId)).map(async (link) => {
        const bytes = await blobs.read(link.blobId);
        return { field: link.field, kind: link.kind, bytes, hash: await bytesHash(bytes) };
      }),
    );
    return [...linked, ...(await held(row))];
  }

  /**
   * Retain a revision. Its snapshots are the row's live fields folded now unless given; with
   * `idempotent`, a revision already holding the same value and snapshots is returned instead.
   */
  async create(
    this: Revisions<MutationCtx>,
    args: {
      table: string;
      rowId: string;
      value?: unknown;
      deleted: boolean;
      origin: Origin;
      replay?: { mutationId: string; ordinal: number; createdAt: number };
      idempotent?: boolean;
      groupId?: string;
      snapshots?: Snapshot[];
    },
  ) {
    const snapshots = args.snapshots ?? (await this.#live(args.table, args.rowId));
    if (snapshots.length > MAX_MERGE_FIELDS_PER_ROW)
      throw hostedError("EMBEDDED_INVALID_ARGUMENT", "Revision has too many merge fields.");
    for (const item of snapshots) {
      if ((await bytesHash(item.bytes)) !== item.hash)
        throw hostedError(
          "EMBEDDED_INVALID_ARGUMENT",
          "merge revision snapshot hash does not match its bytes.",
        );
    }
    const fingerprint = await hashValue({
      deleted: args.deleted,
      value: args.deleted ? null : args.value,
      merge: snapshots.map(({ field, kind, hash }) => ({ field, kind, hash })),
    });
    if (args.idempotent) {
      const existing = await this.ctx.db
        .query("revisions")
        .withIndex("by_table_and_rowid_and_fingerprint", (q) =>
          q.eq("table", args.table).eq("rowId", args.rowId).eq("fingerprint", fingerprint),
        )
        .take(1);
      if (existing[0]) return await this.#value(existing[0]);
    }
    // A replayed revision's id is the one its device minted from the mutation and checkpoint.
    const revId =
      args.replay === undefined
        ? crypto.randomUUID()
        : (
            await hashValue({ mutationId: args.replay.mutationId, ordinal: args.replay.ordinal })
          ).slice(0, 32);
    // A refused write's groups are its own bytes, held inline so the row that lists it carries
    // them to every replica that pulls it; a savepoint's snapshots are its fields' checkpoints.
    const inline = args.origin === "conflict" || args.origin === "rejected";
    await this.ctx.db.insert("revisions", {
      revId,
      groupId: args.groupId ?? args.replay?.mutationId ?? crypto.randomUUID(),
      table: args.table,
      rowId: args.rowId,
      origin: args.origin,
      status: "retained",
      ...(args.value === undefined ? {} : { value: args.value }),
      deleted: args.deleted,
      fingerprint,
      createdAt: args.replay?.createdAt ?? readTime(),
      ...(inline
        ? { groups: snapshots.map(({ field, kind, bytes }) => ({ field, kind, bytes })) }
        : {}),
    });
    await this.#changed(args.table, args.rowId);
    const blobs = new Blobs(this.ctx);
    const fields = new Fields(this.ctx);
    for (const item of inline ? [] : snapshots) {
      const blobId = await blobs.write(await Blobs.split(item.bytes), item.hash);
      if (blobId === null) throw hostedError("EMBEDDED_INVARIANT", "Revision blob is unavailable.");
      const field =
        item.bytes.byteLength === 0
          ? null
          : await fields.read({ table: args.table, rowId: args.rowId, field: item.field });
      // A snapshot holds the field's groups at the epoch it was taken at, which is the one its
      // restore proves against; decoding it here would put a decode on the push path.
      await this.ctx.db.insert("snapshots", {
        revId,
        field: item.field,
        kind: item.kind,
        blobId,
        ...(field === null ? {} : { fieldId: field._id, epoch: field.epoch }),
      });
    }
    const row = await this.#read(args.table, args.rowId, revId);
    if (!row) throw hostedError("EMBEDDED_INVARIANT", "Created revision was not readable.");
    return await this.#value(row);
  }

  /** Make a retained revision the row's active one, republishing its fields where they are held. */
  async restore(this: Revisions<MutationCtx>, table: string, rowId: string, revId: string) {
    const target = await this.#read(table, rowId, revId);
    if (!target) throw hostedError("EMBEDDED_INVALID_ARGUMENT", "Revision not found.");
    if (target.status === "active") return await this.#value(target);
    if (this.holder === "component") await this.#republish(target);
    const active = await this.ctx.db
      .query("revisions")
      .withIndex("by_table_and_rowid_and_status", (q) =>
        q.eq("table", table).eq("rowId", rowId).eq("status", "active"),
      )
      .take(2);
    if (active.length > 1 && active.some((row) => row._id !== target._id))
      throw hostedError("EMBEDDED_INVARIANT", "Revision active state is inconsistent.");
    let prior: Revision | undefined;
    for (const row of active)
      if (row._id !== target._id) {
        await this.ctx.db.patch("revisions", row._id, { status: "retained" });
        prior = row;
      }
    const parentRevId =
      prior && (await this.#lineage(prior.parentRevId, target.revId)) === "unreached"
        ? prior.revId
        : target.parentRevId;
    await this.ctx.db.patch("revisions", target._id, { status: "active", parentRevId });
    await this.#changed(table, rowId);
    return await this.#value({ ...target, status: "active", parentRevId });
  }

  /**
   * Open a new epoch of each field the revision holds, its checkpoint the snapshot rekeyed there;
   * the restored groups are the epoch's clock, so the next group any replica authors stands on them.
   */
  async #republish(this: Revisions<MutationCtx>, target: Revision): Promise<void> {
    const { table, rowId, revId } = target;
    const blobs = new Blobs(this.ctx);
    const fields = new Fields(this.ctx);
    for (const link of await this.#links(target.revId)) {
      const kept = await blobs.read(link.blobId);
      const address = { table, rowId, field: link.field };
      let field = await fields.read(address);
      // An empty snapshot of a field the deployment never held restores nothing.
      if (kept.byteLength === 0 && field === null) continue;
      const prior = await fields.epoch(address);
      const epoch = field ? field.epoch + 1 : prior === undefined ? 0 : prior + 1;
      await fields.lineage(address, epoch);
      const admitted = await this.#admitted(field, kept);
      const engine = new FieldEngine(BigInt(epoch), unhex(await fields.canonical(address)));
      if (kept.byteLength > 0) {
        typed(() =>
          engine.import(Update.decode(new Uint8Array(kept)).rekey(BigInt(epoch)).buffer, link.kind),
        );
      }
      const placed = engine.groupHeights();
      if (placed.length !== admitted.size) throw inadmissible("unknownDependency");
      for (const { groupId, height } of placed) {
        if (admitted.get(groupId) !== height) throw inadmissible("contextMismatch");
      }
      // The checkpoint is the engine's own: a snapshot naming one group twice holds it once.
      const snapshot = engine.snapshot();
      if (kept.byteLength > 0 && snapshot === null) {
        throw hostedError(
          "EMBEDDED_INVALID_ARGUMENT",
          "merge revision snapshot exceeds the checkpoint bound.",
        );
      }
      const bytes = snapshot?.buffer ?? new ArrayBuffer(0);
      const hash = await bytesHash(bytes);
      if (field) {
        await this.ctx.db.patch("fields", field._id, {
          epoch,
          detached: false,
          updatedAt: readTime(),
        });
        // The epoch this restore closed is collectable history from the moment it commits.
        const retention = new Retention(this.ctx);
        await retention.retire(field._id, field.epoch);
        await retention.schedule(field._id);
        field = { ...field, epoch, detached: false };
      } else field = await fields.create(address, link.kind, epoch);
      // An empty field has no checkpoint: its new epoch opens with nothing folded.
      if (bytes.byteLength > 0) {
        const blobId = await blobs.write(await Blobs.split(bytes), hash);
        if (blobId === null)
          throw hostedError("EMBEDDED_INVARIANT", "Revision blob is unavailable.");
        await fields.checkpointWrite(field, {
          blobId,
          bytes: bytes.byteLength,
          hash,
          clock: engine.exportClock(),
        });
      }
      await new Effects(this.ctx).append(field, `restore:${revId}`, engine.groupHeights());
    }
  }

  /**
   * The admitted height of every group `kept` holds, proven against this field's own group rows:
   * one epoch, and each frame byte-identical to a group the field admitted there. A snapshot is
   * carried by whoever created the revision, so its bytes alone prove nothing.
   */
  async #admitted(
    field: Doc<"fields"> | null,
    kept: ArrayBuffer,
  ): Promise<ReadonlyMap<string, bigint>> {
    const admitted = new Map<string, bigint>();
    if (kept.byteLength === 0) return admitted;
    const frames: readonly Frame[] = typed(() => Update.decode(new Uint8Array(kept)).frames);
    const epochs = new Set(frames.map((frame) => frame.epoch));
    if (epochs.size > 1) throw inadmissible("foreignEpoch");
    if (field === null) throw inadmissible("unadmitted");
    const epoch = Number(frames[0]?.epoch ?? 0n);
    // A snapshot holds every group its field had placed at its epoch when it was taken, which is a
    // prefix of that epoch's log (a restore's own groups sort first), so one range answers an
    // honest snapshot; a frame outside it is looked up alone.
    const prefix = await this.ctx.db
      .query("groups")
      .withIndex("by_fieldid_and_epoch_and_appendcursor", (q) =>
        q.eq("fieldId", field._id).eq("epoch", epoch),
      )
      .take(frames.length);
    const held = new Map(prefix.map((row) => [row.groupId, row]));
    for (const frame of frames) {
      const row =
        held.get(frame.group.id) ??
        (await this.ctx.db
          .query("groups")
          .withIndex("by_fieldid_and_epoch_and_groupid", (q) =>
            q.eq("fieldId", field._id).eq("epoch", epoch).eq("groupId", frame.group.id),
          )
          .unique());
      // A row written before digests were recorded cannot vouch for bytes; the store is rebuilt.
      if (row === null || row.digest === undefined) throw inadmissible("unadmitted");
      if (row.digest !== knownOf(frame).digest) throw inadmissible("duplicateIdentity");
      admitted.set(frame.group.id, row.height);
    }
    return admitted;
  }

  /**
   * Delete a retained revision and schedule the removal of its snapshots. The revision leaves
   * every read at once; its snapshots' bytes go a bounded slice a pass.
   */
  async remove(
    this: Revisions<MutationCtx>,
    table: string,
    rowId: string,
    revId: string,
  ): Promise<null> {
    const row = await this.ctx.db
      .query("revisions")
      .withIndex("by_revid", (q) => q.eq("revId", revId))
      .unique();
    if (row && (row.table !== table || row.rowId !== rowId)) return null;
    if (row?.status === "active")
      throw hostedError("EMBEDDED_INVALID_ARGUMENT", "The active revision cannot be removed.");
    if (row) {
      await this.ctx.db.delete("revisions", row._id);
      await this.#changed(table, rowId);
    }
    await this.ctx.scheduler.runAfter(0, REMOVE_PASS, { revId, limit: MAX_DELETE });
    return null;
  }

  /**
   * One slice of a removed revision's snapshots: at most `limit` rows, rescheduling itself while
   * any remain.
   */
  async removePass(this: Revisions<MutationCtx>, revId: string, limit: number): Promise<void> {
    const blobs = new Blobs(this.ctx);
    let deleted = 0;
    while (deleted < limit) {
      const [link] = await this.ctx.db
        .query("snapshots")
        .withIndex("by_revid", (q) => q.eq("revId", revId))
        .take(1);
      if (!link) return;
      const released = await blobs.remove(link.blobId, link._id, limit - deleted);
      deleted += released.deleted;
      if (!released.isDone || deleted >= limit) break;
      await this.ctx.db.delete("snapshots", link._id);
      deleted += 1;
      if (link.fieldId !== undefined) {
        const retention = new Retention(this.ctx);
        if (link.epoch !== undefined) await retention.retire(link.fieldId, link.epoch);
        await retention.schedule(link.fieldId);
      }
    }
    await this.ctx.scheduler.runAfter(0, REMOVE_PASS, { revId, limit });
  }

  async #read(table: string, rowId: string, revId: string): Promise<Revision | null> {
    const row = await this.ctx.db
      .query("revisions")
      .withIndex("by_revid", (q) => q.eq("revId", revId))
      .unique();
    return row?.table === table && row.rowId === rowId ? row : null;
  }

  async #links(revId: string): Promise<Doc<"snapshots">[]> {
    const links = await this.ctx.db
      .query("snapshots")
      .withIndex("by_revid", (q) => q.eq("revId", revId))
      .take(MAX_MERGE_FIELDS_PER_ROW + 1);
    if (links.length > MAX_MERGE_FIELDS_PER_ROW)
      throw hostedError("EMBEDDED_INVARIANT", "Revision has too many merge fields.");
    return links;
  }

  /** Dirties the pages holding the row's revisions; a replica's own pages are its runtime's. */
  async #changed(this: Revisions<MutationCtx>, table: string, rowId: string): Promise<void> {
    if (this.holder !== "component") return;
    await this.ctx.scheduler.runAfter(0, FAN, {
      rows: [{ table: REPLICA_TABLE, id: Revisions.subject(table, rowId), keys: [] }],
    });
  }

  /** The revision as `rev` answers it; `disclose` adds the row a replica stores it as. */
  async #value(row: Revision, disclose = false) {
    const { _id, _creationTime, ...fields } = row;
    return {
      ...(disclose ? { row: { id: _id, fields } } : {}),
      revId: row.revId,
      groupId: row.groupId,
      table: row.table,
      rowId: row.rowId,
      origin: row.origin,
      status: row.status,
      parentRevId: row.parentRevId,
      createdAt: row.createdAt,
      deleted: row.deleted,
      value: row.value,
      merge: [
        ...(await Promise.all(
          (await this.#links(row.revId)).map(async (link) => {
            const blob = await this.ctx.db.get("blobs", link.blobId);
            if (!blob) throw hostedError("EMBEDDED_INVARIANT", "Revision blob is unavailable.");
            return { field: link.field, kind: link.kind, hash: blob.hash };
          }),
        )),
        ...(await held(row)).map(({ field, kind, hash }) => ({ field, kind, hash })),
      ],
    };
  }

  /** Every live field of the row folded into a snapshot. */
  async #live(table: string, rowId: string): Promise<Snapshot[]> {
    const fields = new Fields(this.ctx);
    const rows = await fields.list(table, rowId);
    if (rows === undefined)
      throw hostedError("EMBEDDED_INVARIANT", "Revision has too many merge fields.");
    return await Promise.all(
      rows
        .filter((field) => !field.detached)
        .map(async (field) => {
          const bytes = (await fields.snapshot(field)) ?? new ArrayBuffer(0);
          return { field: field.field, kind: field.kind, bytes, hash: await bytesHash(bytes) };
        }),
    );
  }

  async #lineage(
    parentRevId: string | undefined,
    targetRevId: string,
  ): Promise<"reaches" | "unreached" | "unknown"> {
    const seen = new Set<string>();
    let cursor = parentRevId;
    while (cursor !== undefined && !seen.has(cursor)) {
      const revId = cursor;
      if (revId === targetRevId) return "reaches";
      if (seen.size >= MAX_LINEAGE) return "unknown";
      seen.add(revId);
      const row = await this.ctx.db
        .query("revisions")
        .withIndex("by_revid", (q) => q.eq("revId", revId))
        .unique();
      cursor = row?.parentRevId;
    }
    return "unreached";
  }

  /**
   * One page of a row's revisions, newest first, walked on the creation index alone so the
   * component and a replica's store read it alike. A cursor names the last row a page returned,
   * and the page resumes past it by index: the rest of its creation time, then every earlier one.
   * With `endCursor`, the page runs to that row whatever `numItems` asks, as Convex's reactive
   * pagination expects.
   */
  async #page({ table, rowId }: Where, opts: PaginationOptions) {
    const after = RevisionCursor.decode(opts.cursor);
    const end = RevisionCursor.decode(opts.endCursor ?? null);
    const limit = end === undefined ? opts.numItems : MAX_ROWS;
    const index = "by_table_and_rowid_and_createdat_and_revid";
    const ranges =
      after === undefined
        ? [
            this.ctx.db
              .query("revisions")
              .withIndex(index, (q) => q.eq("table", table).eq("rowId", rowId))
              .order("desc"),
          ]
        : [
            this.ctx.db
              .query("revisions")
              .withIndex(index, (q) =>
                q
                  .eq("table", table)
                  .eq("rowId", rowId)
                  .eq("createdAt", after.createdAt)
                  .lt("revId", after.revId),
              )
              .order("desc"),
            this.ctx.db
              .query("revisions")
              .withIndex(index, (q) =>
                q.eq("table", table).eq("rowId", rowId).lt("createdAt", after.createdAt),
              )
              .order("desc"),
          ];
    const page: Revision[] = [];
    let isDone = true;
    walk: for (const rows of ranges) {
      for await (const row of rows) {
        if (end !== undefined && end.before(row)) break walk;
        if (page.length >= limit) {
          isDone = false;
          break walk;
        }
        page.push(row);
      }
    }
    const last = page.at(-1);
    const continueCursor =
      end === undefined
        ? last === undefined
          ? (opts.cursor ?? "")
          : RevisionCursor.of(last).encode()
        : (opts.endCursor ?? "");
    return { page, isDone: end === undefined ? isDone : false, continueCursor };
  }
}

/** The groups a revision holds inline, with their digests. */
async function held(row: Revision): Promise<Snapshot[]> {
  return await Promise.all(
    (row.groups ?? []).map(async (group) => ({ ...group, hash: await bytesHash(group.bytes) })),
  );
}

/** `run`'s value, with a codec or admission refusal it throws raised as a typed inadmissible one. */
function typed<T>(run: () => T): T {
  try {
    return run();
  } catch (error) {
    const code = ADMISSION_CODES.find((known) => error instanceof Refusal && known === error.code);
    if (code === undefined) throw error;
    throw inadmissible(code);
  }
}
