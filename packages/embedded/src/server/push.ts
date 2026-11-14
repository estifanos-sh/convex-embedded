import { ConvexError, v, type Infer } from "convex/values";
import {
  mutationGeneric,
  type GenericDataModel,
  type GenericMutationCtx,
  type RegisteredMutation,
} from "convex/server";

import { ReplicaId } from "../component/replicas";
import { Meter, type Opened } from "../component/meter";
import type { Dropped } from "../component/sequenced/collect";
import { Lineage } from "../component/sequenced/lineage";
import { Handed } from "../component/sequenced/handed";
import { epochValidator, type Refused } from "../component/sequenced/answers";
import { WIRE_REASON_CHARS } from "../contract/generated";
import { EMBEDDED_UNAUTHENTICATED_IDENTITY_KEY, currentRuntime } from "../contract/wire";
import { unbase64 } from "../lib/base64";
import { Hex } from "../lib/digest";
import { hostedError, redacted } from "../lib/error";
import { Limit, type Usage } from "../lib/limit";
import { LIMITS } from "../lib/limits";
import { record as recordOf } from "../lib/record";
import { DocumentSize } from "../lib/size";
import { Writer } from "../sequence/id";
import { Schema } from "../sequence/schema";
import {
  type Batch,
  type BatchAnswer,
  batchAnswerValidator,
  type Forwarded,
  forwardedValidator,
  batchValidator,
  Envelopes,
  type RecordAnswer,
  type Replayed,
  runtimeRequestValidator,
} from "./batch";
import { Identities } from "./identities";
import { Lineages } from "./lineage";
import type { Installation } from "./installation";
import { assertReplicated } from "./query";
import { Settle } from "./settle";
import { Transport } from "./transport";
import type { Born, Collected, Delta, Snapshot, Tail } from "../../../../docs/spec/fields/log.yaml";
import type { Seeded } from "../../../../docs/spec/fields/log.yaml";
import type { Refused as Reclaimed } from "../../../../docs/spec/sync/reclaim.yaml";
import type { Begin, Pushed } from "../../../../docs/spec/sync/reset.md";
import type { Admitted, Run } from "../../../../docs/spec/mutations/replay.yaml";
import type { Carried, Forward } from "../../../../docs/spec/sync/push.yaml";
import type { Partitioned } from "../../../../docs/spec/mutations/admission.yaml";
import type {
  Line,
  Room,
  Started,
  System,
} from "../../../../docs/spec/runtime/limits/transactions.yaml";

/** {@link Seeded}, {@link Begin}, {@link Forward} */
const pushRequestValidator = v.union(
  batchValidator,
  v.object({
    kind: v.literal("upload"),
    replicaId: v.string(),
    localStorageId: v.string(),
    sha256: v.string(),
    size: v.number(),
    runtime: runtimeRequestValidator,
    epoch: epochValidator,
  }),
  v.object({
    kind: v.literal("uploaded"),
    replicaId: v.string(),
    localStorageId: v.string(),
    storageId: v.string(),
    runtime: runtimeRequestValidator,
    epoch: epochValidator,
  }),
  /** {@link Seeded} */
  v.object({
    kind: v.literal("open"),
    runtime: runtimeRequestValidator,
    epoch: epochValidator,
    fields: v.array(
      v.object({
        table: v.string(),
        rowId: v.string(),
        field: v.string(),
        digest: v.string(),
        cap: v.optional(v.string()),
        upTo: v.optional(v.int64()),
      }),
    ),
  }),
  v.object({ kind: v.literal("reset"), runtime: runtimeRequestValidator }),
  v.object({
    kind: v.literal("forward"),
    replicaId: v.string(),
    replicaRoot: v.string(),
    runtime: runtimeRequestValidator,
    functionName: v.string(),
    args: v.any(),
  }),
);

/** {@link Seeded} */
const openAnswerValidator = v.object({
  fields: v.array(v.object({ field: v.string(), cap: v.string(), upTo: v.int64() })),
});
type OpenAnswer = Infer<typeof openAnswerValidator>;

const uploadAnswerValidator = v.union(
  v.object({ uploadUrl: v.string() }),
  v.object({ storageId: v.string() }),
);
type UploadAnswer = Infer<typeof uploadAnswerValidator>;

type Request = Infer<typeof pushRequestValidator>;

/** The endpoint as Convex names it in a refusal of its arguments. */
const PUSH = "embedded:push";
type Ctx = GenericMutationCtx<GenericDataModel>;

export class Push {
  /**
   * What a call holds back once its first record ran: a refusal's reserve below the line at which
   * Convex warns of a transaction near its limits ({@link Meter.LINE}).
   */
  static readonly #LATER: Partial<Usage> = Meter.plus(Meter.SETTLE, Meter.LINE);

  readonly mutation: RegisteredMutation<
    "public",
    { request: Request },
    Promise<BatchAnswer | UploadAnswer | Forwarded | OpenAnswer | null>
  >;

  constructor(private readonly installation: Installation) {
    this.mutation = mutationGeneric({
      args: { request: pushRequestValidator },
      returns: v.union(
        batchAnswerValidator,
        uploadAnswerValidator,
        forwardedValidator,
        openAnswerValidator,
        v.null(),
      ),
      handler: async (ctx, { request }) => {
        switch (request.kind) {
          case "batch":
            return await this.batch(ctx, request);
          case "upload":
          case "uploaded":
            return await this.upload(ctx, request);
          case "open":
            return await this.open(ctx, request);
          case "forward":
            return await this.forward(ctx, request);
          case "reset":
            currentRuntime(request.runtime);
            await ctx.runMutation(this.installation.component.contracts.reset, {});
            return null;
        }
      },
    });
  }

  /**
   * {@link Run}, {@link Pushed}, {@link Admitted}, {@link Line}, {@link Reclaimed}, {@link Delta},
   * {@link Born}, {@link Started}, {@link System}, {@link Room}
   */
  private async batch(ctx: Ctx, request: Batch): Promise<BatchAnswer> {
    const { manifest } = this.installation;
    if (
      ReplicaId.decode(request.replicaId) === undefined ||
      ReplicaId.decode(request.replicaRoot) === undefined
    )
      throw Push.#replicaIdRefused();
    const runtime = currentRuntime(request.runtime);
    const { deployment, replicaId, replicaRoot, acked, epoch } = request;
    const writer = Writer.replica(replicaId).bytes.slice().buffer;
    const meter = new Meter(ctx);
    const identity = await Identities.of(ctx);
    const key = identity ?? EMBEDDED_UNAUTHENTICATED_IDENTITY_KEY;
    if (request.partition === undefined ? request.acked < 0 : request.partition !== key)
      return {
        answers: request.records.map(() => Push.#unbound()),
        room: await Push.#room(meter, {}, undefined, {}, 0, { bytes: 0, largest: 0 }),
      };
    const opened: Opened = { count: 0 };
    const guarded = Meter.guard(ctx, opened);
    const lineages = new Lineages(guarded, this.installation);
    const answers: RecordAnswer[] = [];
    /** The counter the replica is settled through, once a record of this call was reclaimed. */
    let reclaimed: number | undefined;
    /** {@link Admitted} */
    let through = -1;
    const written = new Map<string, { table: string; rowId: string }>();
    const tails = new Map<string, Handed>();
    const woken = new Map<string, string>();
    const born = new Map<string, unknown>();
    let folds: Partial<Usage> = {};
    let hold: Partial<Usage> = {};
    const result = { bytes: DocumentSize.value({ answers: [], room: 0 }), largest: 0 };
    const answer = (held: RecordAnswer): void => {
      const bytes = DocumentSize.value(held);
      result.bytes += bytes;
      result.largest = Math.max(result.largest, bytes);
      answers.push(held);
    };
    let costliest = 0;
    const refuse = async (
      pushed: Batch["records"][number],
      error: Refused,
      gone: Dropped[] = [],
    ): Promise<void> => {
      const { admitted, ...refused } = await guarded.runMutation(
        this.installation.component.receipts.refuse,
        {
          writer,
          ...(identity === undefined ? {} : { identity }),
          root: replicaRoot,
          envelope: Envelopes.of(deployment, replicaId, runtime.contractId, pushed),
          clock: pushed.clock,
          minted: pushed.minted,
          rows: pushed.fields.map(({ row }) => row),
          acked,
          error,
          epoch,
          gone,
        },
      );
      answer({ ...refused, rows: [] });
      if (admitted) return;
      through = Math.max(through, refused.readyThrough);
      if (refused.outcome === "reclaimed" || refused.outcome === "acked")
        reclaimed = Math.max(reclaimed ?? refused.readyThrough, refused.readyThrough);
    };
    let most: Partial<Usage> = {};
    let ran: Usage | undefined;
    let lookedMost = 0;
    let cut = false;
    let unmetered = Meter.UNREAD;
    const unnamed = new Set<string>();
    for (const [at, pushed] of request.records.entries()) {
      const used = Meter.usage(await meter.metrics());
      if (ran !== undefined) most = Meter.most(most, ran, used);
      ran = used;
      if (reclaimed !== undefined) {
        answer({ outcome: "out-of-order", readyThrough: reclaimed, rows: [] });
        continue;
      }
      const began = opened.count;
      const births = Math.ceil((born.size + pushed.fields.length) / LIMITS.arrayItems);
      const room = LIMITS.pushContexts - opened.count - LIMITS.settleContexts - births;
      if (at > 0 && (result.bytes + result.largest > LIMITS.functionResultBytes || room < 1)) {
        cut = true;
        break;
      }
      if (pushed.counter <= through) {
        await refuse(pushed, Push.#limited("a record its replica already answered"));
        continue;
      }
      const rows = Meter.born(
        pushed.fields.length,
        pushed.fields.reduce((sum, { table, field }) => {
          const kind = this.installation.kinds.get(table)?.get(field);
          return sum + (kind === undefined ? 0 : Schema.containers(kind));
        }, 0),
        pushed.fields.reduce((bytes, { row }) => bytes + row.byteLength, 0),
      );
      hold = Meter.max(hold, rows);
      const reserve = Meter.plus(Meter.plus(at === 0 ? Meter.SETTLE : Push.#LATER, folds), rows);
      const { args, ...rest } = pushed;
      lineages.clear();
      const ids = [args, pushed.fields.map(({ rowId }) => rowId)];
      const inserting = pushed.inserts.flatMap(({ localId }) =>
        localId === undefined ? [] : [localId],
      );
      const looked = lineages.asked(ids, inserting);
      lookedMost = Math.max(lookedMost, looked);
      const need = Meter.plus(reserve, Meter.record(looked));
      const short = Meter.short(await meter.metrics(), need);
      if (short !== undefined) {
        if (at === 0) await refuse(pushed, Push.#limited(short));
        cut = true;
        break;
      }
      if (pushed.oversize !== undefined) {
        await refuse(pushed, Push.#limited(Limit.arguments(PUSH, pushed.oversize)));
        continue;
      }
      if (pushed.failed !== undefined) {
        await refuse(pushed, { code: "EMBEDDED_REJECTED", reason: Push.#bounded(pushed.failed) });
        continue;
      }
      const stray = lineages.stray(pushed.fields);
      if (stray !== undefined) {
        await refuse(pushed, {
          code: "EMBEDDED_REJECTED",
          reason: Push.#bounded(
            `Embedded field row ${stray} is not an id of its replicated table.`,
          ),
        });
        continue;
      }
      await lineages.find(ids, inserting);
      const authored = await lineages.bind(recordOf(args) ?? {});
      const fields = await lineages.bindFields(pushed.fields);
      const limits = await meter.residual(reserve);
      const refs = new Set([...Push.#refs(fields), ...unnamed]);
      try {
        assertReplicated(manifest, pushed.functionName, "mutation");
        if (Object.hasOwn(authored, Transport.FIELD))
          throw hostedError(
            "EMBEDDED_INVALID_ARGUMENT",
            `Embedded mutation argument ${Transport.FIELD} is reserved.`,
          );
        const replayed = Push.#answer(
          await ctx.runMutation(
            Transport.reference<"mutation">(pushed.functionName),
            {
              ...authored,
              [Transport.FIELD]: {
                replay: {
                  deployment,
                  replicaId,
                  replicaRoot,
                  contractId: runtime.contractId,
                  epoch,
                  acked,
                  seq: at + 1,
                  pushed: { ...rest, fields },
                  written: [...written.values()],
                  tails: [...refs].flatMap((field) => {
                    const tail = tails.get(field);
                    return tail === undefined ? [] : [{ field, tail: tail.wire }];
                  }),
                  woken: [...refs].flatMap((field) => {
                    const job = woken.get(field);
                    return job === undefined ? [] : [{ field, job }];
                  }),
                  named: lineages.known(),
                  numbers: lineages.numbers,
                  unmetered,
                  room: LIMITS.pushContexts - opened.count - LIMITS.settleContexts - births,
                },
              },
            },
            { transactionLimits: limits },
          ),
        );
        const {
          written: wrote,
          tails: read,
          woken: moved,
          born: started,
          named: known,
          numbers,
          unmetered: snapshot,
          contexts,
          ...replied
        } = replayed;
        opened.count += contexts;
        costliest = Math.max(costliest, opened.count - began);
        unmetered = Meter.more(unmetered, snapshot);
        lineages.hand(known, numbers);
        const named = Push.#refs(await lineages.bindFields(pushed.fields));
        for (const row of wrote) written.set(`${row.table}\u0000${row.rowId}`, row);
        for (const { field, tail } of read) {
          tails.set(field, (tails.get(field) ?? new Handed()).merge(tail));
          if (!named.has(field)) unnamed.add(field);
        }
        for (const { field, job } of moved) woken.set(field, job);
        for (const { field, kind } of started) born.set(field, kind);
        if ([...named, ...started.map(({ field }) => field)].some((field) => born.has(field)))
          folds = Meter.plus(folds, rows);
        answer(replied);
      } catch (error) {
        const limit = await Push.#limit(meter, error);
        if (limit !== undefined && at > 0) {
          cut = true;
          break;
        }
        opened.count =
          LIMITS.pushContexts - LIMITS.settleContexts - Math.ceil(born.size / LIMITS.arrayItems);
        await refuse(
          pushed,
          await Push.#refusal(ctx, error, limit),
          await this.#gone(guarded, fields, written),
        );
      }
    }
    if (born.size > 0) {
      if (ran !== undefined) most = Meter.most(most, ran, await meter.used());
      ran = undefined;
      most = Meter.plus(most, Meter.times(folds, 1 / answers.length));
    }
    const room = cut
      ? 0
      : Math.min(
          await Push.#room(meter, most, ran, Meter.plus(folds, hold), lookedMost, result),
          Math.max(1, Math.floor(LIMITS.pushContexts / Math.max(1, costliest))),
        );
    if (born.size > 0) await this.#born(guarded, meter, born);
    return { answers, room };
  }

  /** {@link Born} */
  async #born(ctx: Ctx, meter: Meter, born: ReadonlyMap<string, unknown>): Promise<void> {
    const { fields } = this.installation.component;
    const all = [...born].map(([field, kind]) => ({ field, kind }));
    try {
      for (let at = 0; at < all.length; at += LIMITS.arrayItems)
        await ctx.runMutation(
          fields.born,
          { fields: all.slice(at, at + LIMITS.arrayItems) },
          { transactionLimits: await meter.residual(Meter.SETTLE) },
        );
    } catch (error) {
      throw (await meter.refuse(error)) ?? error;
    }
  }

  /** {@link Carried}, {@link Snapshot} */
  static async #room(
    meter: Meter,
    most: Partial<Usage>,
    ran: Usage | undefined,
    held: Partial<Usage>,
    looked: number,
    result: { readonly bytes: number; readonly largest: number },
  ): Promise<number> {
    const metrics = await meter.metrics();
    const each = ran === undefined ? most : Meter.most(most, ran, Meter.usage(metrics));
    const line = Meter.plus(Push.#LATER, held);
    const need = Meter.max(Meter.plus(line, Meter.record(looked)), Meter.plus(line, each));
    if (Meter.short(metrics, need) !== undefined) return 0;
    const answered =
      result.largest === 0
        ? Number.POSITIVE_INFINITY
        : Math.floor((LIMITS.functionResultBytes - result.bytes) / result.largest);
    return Math.max(0, Math.min(LIMITS.arrayItems, answered, Meter.many(metrics, each, need) + 1));
  }

  /** {@link Collected}, {@link Snapshot}, {@link Room} */
  async #gone(
    ctx: Ctx,
    fields: readonly { table: string; rowId: string }[],
    written: ReadonlyMap<string, unknown>,
  ): Promise<Dropped[]> {
    const { kinds } = this.installation;
    const unwritten = [
      ...new Map(fields.map((row) => [`${row.table}\u0000${row.rowId}`, row])),
    ].flatMap(([key, row]) => (written.has(key) ? [] : [row]));
    if (unwritten.length === 0) return [];
    const standing = await Settle.stand(ctx, unwritten);
    return unwritten
      .filter((_, at) => standing[at] !== true)
      .map(({ table, rowId }) => ({
        table,
        rowId,
        fields: [...(kinds.get(table)?.keys() ?? [])].map((named) =>
          Lineage.ref(table, rowId, named),
        ),
      }));
  }

  /** {@link Tail} */
  static #refs(
    this: void,
    fields: readonly { table: string; rowId: string; field: string }[],
  ): Set<string> {
    return new Set(fields.map(({ table, rowId, field }) => Lineage.ref(table, rowId, field)));
  }

  /** {@link Partitioned} */
  static #unbound(this: void): RecordAnswer {
    return { outcome: "unbound", readyThrough: -1, rows: [] };
  }

  /** The Convex limit a record's run crossed, by Convex's text or the component's compile. */
  static async #limit(meter: Meter, error: unknown): Promise<string | undefined> {
    const crossed = (await meter.refuse(error))?.data.message;
    if (crossed !== undefined) return crossed;
    const data = error instanceof ConvexError ? recordOf(error.data) : undefined;
    return data?.code === "EMBEDDED_INADMISSIBLE" && data.refusal === "limitExceeded"
      ? typeof data.message === "string"
        ? data.message
        : "limitExceeded"
      : undefined;
  }

  /** A refusal `limitExceeded` for `reason`. */
  static #limited(this: void, reason: string): Refused {
    return {
      code: "EMBEDDED_INADMISSIBLE",
      refusal: "limitExceeded",
      reason: Push.#bounded(reason),
    };
  }

  /** Why a refused record wrote nothing, as its device and a resend read it. */
  static async #refusal(ctx: Ctx, error: unknown, limit: string | undefined): Promise<Refused> {
    if (limit !== undefined) return Push.#limited(limit);
    const { requestId } = await ctx.meta.getRequestMetadata();
    const disclosed = redacted(error, requestId);
    return {
      code: "EMBEDDED_REJECTED",
      reason: Push.#bounded(disclosed.message),
      ...("data" in disclosed ? { data: disclosed.data } : {}),
    };
  }

  static #bounded(this: void, reason: string): string {
    return Array.from(reason).slice(0, WIRE_REASON_CHARS).join("");
  }

  /** {@link Forward} */
  private async forward(
    ctx: Ctx,
    request: Extract<Request, { kind: "forward" }>,
  ): Promise<Forwarded> {
    if (
      ReplicaId.decode(request.replicaId) === undefined ||
      ReplicaId.decode(request.replicaRoot) === undefined
    )
      throw Push.#replicaIdRefused();
    currentRuntime(request.runtime);
    const { functionName } = request;
    assertReplicated(this.installation.manifest, functionName, "mutation");
    const authored = recordOf(request.args) ?? {};
    if (Object.hasOwn(authored, Transport.FIELD))
      throw hostedError(
        "EMBEDDED_INVALID_ARGUMENT",
        `Embedded mutation argument ${Transport.FIELD} is reserved.`,
      );
    return await ctx.runMutation(Transport.reference<"mutation">(functionName), {
      ...authored,
      [Transport.FIELD]: { forward: {} },
    });
  }

  /** A record's answer as its replicated mutation returned it. */
  static #answer(this: void, value: unknown): Replayed {
    const answered = recordOf(value);
    if (typeof answered?.outcome !== "string" || !Array.isArray(answered.rows))
      throw hostedError(
        "EMBEDDED_INVARIANT",
        "An Embedded mutation transport answered a replay with no record answer.",
      );
    // The transport's own return, which its validator checked.
    return answered as Replayed;
  }

  /**
   * A replica's upload of a file it stored. `upload` reserves it under the caller's identity and
   * replica by its local id, digest and size, and answers an upload URL, or the file an earlier
   * attempt bound. `uploaded` binds the file that URL stored once the digest and size Convex
   * recorded for it are the ones reserved. Every file the deployment admits through this endpoint
   * is bound to the replica that reserved it, so it is the deployment's copy of that device's
   * file, and the replay of the device's own delete removes it.
   */
  private async upload(
    ctx: Ctx,
    request: Extract<Request, { kind: "upload" | "uploaded" }>,
  ): Promise<UploadAnswer> {
    const { component } = this.installation;
    if (ReplicaId.decode(request.replicaId) === undefined) throw Push.#replicaIdRefused();
    currentRuntime(request.runtime);
    if (request.localStorageId.length === 0) {
      throw hostedError("EMBEDDED_INVALID_ARGUMENT", "An upload's localStorageId is empty.");
    }
    const identity = await Identities.of(ctx);
    const key = {
      ...(identity === undefined ? {} : { identity }),
      replicaId: request.replicaId,
      localStorageId: request.localStorageId,
    };
    if (request.kind === "upload") {
      if (!/^[0-9a-f]{64}$/.test(request.sha256)) {
        throw hostedError(
          "EMBEDDED_INVALID_ARGUMENT",
          "An upload's sha256 must be a lowercase 64-character hex digest.",
        );
      }
      if (!Number.isSafeInteger(request.size) || request.size < 0) {
        throw hostedError(
          "EMBEDDED_INVALID_ARGUMENT",
          "An upload's size must be a nonnegative safe integer.",
        );
      }
      const bound = await ctx.runMutation(component.protocol.reserve, {
        request: { ...key, sha256: request.sha256, size: request.size },
        epoch: request.epoch,
      });
      return bound === null
        ? { uploadUrl: await ctx.storage.generateUploadUrl() }
        : { storageId: bound };
    }
    const storageId = ctx.db.system.normalizeId("_storage", request.storageId);
    const stored = storageId === null ? null : await ctx.db.system.get("_storage", storageId);
    if (stored === null) {
      throw hostedError("EMBEDDED_INVALID_ARGUMENT", `File ${request.storageId} not found.`);
    }
    return {
      storageId: await ctx.runMutation(component.protocol.bind, {
        request: {
          ...key,
          storageId: stored._id,
          // A `_storage` document carries its digest base64; a reservation keeps it hex.
          sha256: Hex.encode(unbase64(stored.sha256)),
          size: stored.size,
          creationTime: stored._creationTime,
        },
        epoch: request.epoch,
      }),
    };
  }

  /** {@link Seeded} */
  private async open(ctx: Ctx, request: Extract<Request, { kind: "open" }>): Promise<OpenAnswer> {
    currentRuntime(request.runtime);
    return { fields: await Settle.seed(ctx, this.installation, request.fields) };
  }

  static #replicaIdRefused(this: void) {
    return hostedError(
      "EMBEDDED_INVALID_ARGUMENT",
      "Replica ID must be a nonzero lowercase 32-hex value.",
    );
  }
}
