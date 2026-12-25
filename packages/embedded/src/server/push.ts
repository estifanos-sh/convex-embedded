import { v, type Infer } from "convex/values";
import {
  mutationGeneric,
  type GenericDataModel,
  type GenericMutationCtx,
  type RegisteredMutation,
} from "convex/server";

import { ReplicaId } from "../component/replicaid";
import { ReplicaName } from "../component/replicaname";
import { epochValidator } from "../component/sequenced/answers";
import { EMBEDDED_UNAUTHENTICATED_IDENTITY_KEY, wireContractId } from "../contract/wire";
import { unbase64 } from "../lib/base64";
import { Hasher, Hex } from "../lib/digest";
import { Domain } from "../lib/domain";
import {
  hostedError,
  inadmissible,
  peerRefused,
  redacted,
  replicaRefused,
  sealedArgument,
  unheldAudience,
  unmade,
} from "../lib/error";
import {
  contractValidator,
  decodeSentPush,
  type Barred,
  type Kept,
  barredValidator,
  keptCrossing,
  keptValidator,
  type Push as Pushing,
  type PushAnswer,
  pushAnswerValidator,
  type SentPush,
  sentPushValidator,
} from "./batch";
import type { Installation } from "./installation";
import type { Replays } from "./replays";
import { Lineages } from "./lineage";
import { Settles } from "./settles";
import { ensureReplicated } from "./query";
import { Principal } from "./principal";
import { Settle } from "./settle";
import { Transport } from "./transport";
import { Forwards } from "./forwards";
import { Call } from "./call";
import { Meter } from "../component/meter";
import { Nest } from "./nest";
import type { Seeded } from "../../../../docs/spec/fields/log.yaml";
import type { Behind } from "../../../../docs/spec/storage/ids.md";
import type { Begin } from "../../../../docs/spec/sync/reset.md";
import type { Batch, Forward } from "../../../../docs/spec/sync/push.yaml";
import type { Barrier } from "../../../../docs/spec/mutations/online.yaml";
import type { Carried as CarriedLaw } from "../../../../docs/spec/mutations/admission.yaml";
import type { Members } from "../../../../docs/spec/sync/peers.yaml";
import type { Wire } from "../../../../docs/spec/sync/contracts.yaml";
import type { PartitionedLane } from "../../../../docs/spec/sync/auth/switch.yaml";
import type {
  Reserve,
  Bind,
  Partitioned,
  Provenance,
} from "../../../../docs/spec/files/upload.yaml";

/** {@link Forward}, {@link Barrier} */
const waitingFields = () => ({
  replicaId: v.string(),
  /** docs/spec/storage/outbox.md, Twice */
  mutationId: v.string(),
  /** docs/spec/storage/outbox.md, Late */
  next: v.optional(v.number()),
  /** {@link PartitionedLane} */
  partition: v.string(),
  replicaRoot: v.optional(v.string()),
  contract: contractValidator(),
});

/** {@link Seeded}, {@link Begin}, {@link Forward} */
const pushRequestValidator = () =>
  v.union(
    sentPushValidator(),
    v.object({
      kind: v.literal("upload"),
      replicaId: v.string(),
      localStorageId: v.string(),
      partition: v.string(),
      sha256: v.string(),
      size: v.number(),
      sealed: v.union(v.literal(false), v.string()),
      contract: contractValidator(),
      epoch: epochValidator(),
    }),
    v.object({
      kind: v.literal("uploaded"),
      replicaId: v.string(),
      localStorageId: v.string(),
      partition: v.string(),
      storageId: v.string(),
      contract: contractValidator(),
      epoch: epochValidator(),
    }),
    /** {@link Seeded} */
    v.object({
      kind: v.literal("open"),
      contract: contractValidator(),
      epoch: epochValidator(),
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
    v.object({ kind: v.literal("reset"), contract: contractValidator() }),
    /** {@link Members} */
    v.object({
      kind: v.literal("directory"),
      contract: contractValidator(),
      replicaId: v.string(),
      key: v.bytes(),
      relay: v.optional(v.string()),
      proof: v.bytes(),
      published: v.bytes(),
    }),
    /** {@link Barrier} */
    v.object({
      kind: v.literal("refuse"),
      ...waitingFields(),
      refusal: barredValidator(),
    }),
    /** {@link Forward} */
    v.object({
      kind: v.literal("forward"),
      ...waitingFields(),
      /** docs/spec/fields/base.yaml, Restart */
      crossed: v.boolean(),
      /** docs/spec/sync/reset.md, Pushed */
      epoch: v.union(v.string(), v.null()),
      functionName: v.string(),
      args: v.any(),
    }),
  );

/** {@link Seeded} */
const openAnswerValidator = () =>
  v.object({
    fields: v.array(v.object({ field: v.string(), cap: v.string(), upTo: v.int64() })),
  });
type OpenAnswer = Infer<ReturnType<typeof openAnswerValidator>>;

const uploadAnswerValidator = () =>
  v.union(
    v.object({ uploadUrl: v.string() }),
    v.object({ storageId: v.string() }),
    v.object({ unbound: v.literal(true) }),
  );
type UploadAnswer = Infer<ReturnType<typeof uploadAnswerValidator>>;

/** {@link Wire} */
export const pushReturnsValidator = () =>
  v.union(
    pushAnswerValidator(),
    uploadAnswerValidator(),
    ...keptValidator().members,
    openAnswerValidator(),
    v.null(),
  );

type Request = Infer<ReturnType<typeof pushRequestValidator>>;
type ForwardKey = Pick<Extract<Request, { kind: "forward" }>, "replicaId" | "mutationId" | "next">;

type Ctx = GenericMutationCtx<GenericDataModel>;

export class Push {
  readonly mutation: RegisteredMutation<
    "public",
    { request: Request },
    Promise<PushAnswer | UploadAnswer | Kept | OpenAnswer | null>
  >;

  constructor(
    private readonly installation: Installation,
    private readonly replaying: ReadonlyMap<string, Replays> = new Map(),
  ) {
    this.mutation = mutationGeneric({
      get args() {
        return { request: pushRequestValidator() };
      },
      handler: async (ctx, { request }) => {
        switch (request.kind) {
          case "push":
            return await this.push(ctx, request);
          case "upload":
          case "uploaded":
            return await this.upload(ctx, request);
          case "open":
            return await this.open(ctx, request);
          case "forward":
            return await this.forward(ctx, request);
          case "refuse":
            return await this.refuse(ctx, request);
          case "directory":
            return await this.list(ctx, request);
          case "reset":
            wireContractId(request.contract);
            await ctx.runMutation(this.installation.component.contracts.reset, {
              handles: await Settles.handles(),
            });
            return null;
        }
      },
    });
  }

  /** {@link ReplayTransport} */
  records(
    module: string,
  ): RegisteredMutation<"public", { request: SentPush }, Promise<PushAnswer>> {
    return mutationGeneric({
      get args() {
        return { request: sentPushValidator() };
      },
      handler: async (ctx, { request }) => await this.push(ctx, request, module),
    });
  }

  /** {@link CarriedLaw}, {@link Batch} */
  private async push(ctx: Ctx, sent: SentPush, module?: string): Promise<PushAnswer> {
    wireContractId(sent.contract);
    const request = decodeSentPush(sent);
    if (
      ReplicaName.decode(request.replicaId) === undefined ||
      ReplicaId.decode(request.replicaRoot) === undefined ||
      (request.retired ?? []).some((retired) => ReplicaName.decode(retired) === undefined)
    )
      throw replicaRefused();
    if (request.records.length > 1)
      throw hostedError("EMBEDDED_INVALID_ARGUMENT", "A push call carries one record.");
    if (request.carried === true) Push.#carried(request);
    // docs/spec/mutations/replay.yaml, Transport
    const [pushed] = request.records;
    if (
      module !== undefined &&
      (pushed === undefined ||
        request.asked !== undefined ||
        new Transport(pushed.functionName).module !== module)
    )
      throw hostedError(
        "EMBEDDED_INVALID_ARGUMENT",
        "A module's transport takes one record of its own module, and asks nothing.",
      );
    try {
      return await Call.push(ctx, request, this.installation, this.replaying);
    } catch (error) {
      throw unmade(error);
    }
  }

  /** {@link Members} */
  private async list(ctx: Ctx, request: Extract<Request, { kind: "directory" }>): Promise<null> {
    const { replicaId, key, relay, proof, published } = request;
    if (ReplicaName.decode(replicaId) === undefined) throw replicaRefused();
    wireContractId(request.contract);
    const caller = await Principal.open(ctx);
    if (caller === undefined) throw peerRefused("A signed-out device holds no directory row.");
    const principal = caller.key;
    const held = new Uint8Array(key);
    const signed = new Hasher(Domain.DIRECTORY).text(principal).fixed(held).finish();
    if (held.length !== 32 || !(await Push.#proves(key, proof, signed.slice())))
      throw peerRefused("A device key's proof of possession does not hold.");
    await ctx.runMutation(this.installation.component.directory.write, {
      principal,
      user: caller.name,
      key: Hex.encode(held),
      ...(relay === undefined ? {} : { relay }),
      replica: replicaId,
      published,
    });
    return null;
  }

  static async #proves(
    this: void,
    key: ArrayBuffer,
    proof: ArrayBuffer,
    message: Uint8Array<ArrayBuffer>,
  ): Promise<boolean> {
    const ed25519 = { name: "Ed25519" } as const;
    try {
      const held = await crypto.subtle.importKey("raw", key, ed25519, false, ["verify"]);
      return await crypto.subtle.verify(ed25519, held, proof, message);
    } catch {
      return false;
    }
  }

  /** {@link CarriedLaw} */
  static #carried(this: void, request: Pushing): void {
    if (request.acked >= 0 || request.asked !== undefined || request.retired !== undefined)
      throw hostedError(
        "EMBEDDED_INVALID_ARGUMENT",
        "A carried push names no `acked` or retired writer and asks no answers.",
      );
    if (
      request.held !== undefined ||
      request.records.some(
        ({ files, uploads, held }) =>
          files.length > 0 || uploads.length > 0 || (held?.length ?? 0) > 0,
      )
    )
      throw hostedError(
        "EMBEDDED_INVALID_ARGUMENT",
        "A carried push holds no record with files, uploads or held fields; its author pushes those.",
      );
  }

  /** {@link Forward}, {@link PartitionedLane} */
  private async forward(
    ctx: Ctx,
    request: Extract<Request, { kind: "forward" }>,
  ): Promise<Kept | { unbound: true }> {
    const key = await Push.#waiting(ctx, request);
    if (key === undefined) return { unbound: true };
    const { functionName, epoch } = request;
    const waiting = { ...key, epoch };
    const token = Nest.token();
    try {
      ensureReplicated(this.installation.manifest, functionName, "mutation");
      /** {@link Behind} */
      const { bound: authored } = await new Lineages(ctx, this.installation, {
        get: async (_table, id) => await ctx.db.get(id),
      }).bind({ bound: request.args });
      return await ctx.runMutation(new Transport(functionName).reference<"mutation">(), {
        [Transport.FIELD]: { forward: { ...waiting, token, crossed: request.crossed } },
        [Transport.ARGS]: authored,
      });
    } catch (error) {
      // docs/spec/storage/outbox.md, Twice
      const kept = Nest.parted(error, token);
      if (kept !== undefined) return keptCrossing.decode(kept);
      return await this.#refused(ctx, waiting, error);
    }
  }

  /** {@link Barrier}, {@link PartitionedLane} */
  private async refuse(
    ctx: Ctx,
    request: Extract<Request, { kind: "refuse" }>,
  ): Promise<Kept | { unbound: true }> {
    const waiting = await Push.#waiting(ctx, request);
    if (waiting === undefined) return { unbound: true };
    const { refusal } = request;
    return await this.#refused(ctx, waiting, Push.#refusal(refusal), refusal);
  }

  /** {@link Barrier} */
  static #refusal(this: void, kind: Barred): Error {
    switch (kind) {
      case "sealed":
        return sealedArgument();
      case "unheld":
        return unheldAudience();
      case "limit":
        return inadmissible(
          "limitExceeded",
          "The call crossed one of Convex's transaction limits, so none of its writes were kept.",
        );
    }
  }

  /** {@link PartitionedLane} */
  static async #waiting(
    this: void,
    ctx: Ctx,
    request: Extract<Request, { kind: "forward" | "refuse" }>,
  ): Promise<ForwardKey | undefined> {
    const { replicaId, mutationId, next } = request;
    if (
      ReplicaName.decode(replicaId) === undefined ||
      ReplicaId.decode(request.replicaRoot ?? replicaId) === undefined
    )
      throw replicaRefused();
    if (next !== undefined && (!Number.isSafeInteger(next) || next < 0))
      throw hostedError("EMBEDDED_INVALID_ARGUMENT", "A forward's next record is no counter.");
    wireContractId(request.contract);
    const identity = (await Principal.open(ctx))?.key;
    if (request.partition !== (identity ?? EMBEDDED_UNAUTHENTICATED_IDENTITY_KEY)) return undefined;
    return { replicaId, mutationId, ...(next === undefined ? {} : { next }) };
  }

  /** docs/spec/storage/outbox.md, Twice; {@link Barrier} */
  async #refused(
    ctx: Ctx,
    waiting: ForwardKey & { readonly epoch?: string | null },
    error: unknown,
    barred?: Barred,
  ): Promise<Kept> {
    const meter = new Meter(ctx);
    try {
      const { requestId } = await ctx.meta.getRequestMetadata();
      const refused = redacted((await meter.refuse(error)) ?? error, requestId);
      const outcome = { refused: { ...refused, ...(barred === undefined ? {} : { barred }) } };
      const forwards = new Forwards(this.installation.component);
      return (await forwards.file(ctx, { ...waiting, outcome })) ?? outcome;
    } catch (unfiled) {
      throw (await meter.refuse(unfiled)) ?? unfiled;
    }
  }

  /** {@link Reserve}, {@link Bind}, {@link Provenance}, {@link Partitioned} */
  private async upload(
    ctx: Ctx,
    request: Extract<Request, { kind: "upload" | "uploaded" }>,
  ): Promise<UploadAnswer> {
    const { component } = this.installation;
    if (ReplicaId.decode(request.replicaId) === undefined) throw replicaRefused();
    wireContractId(request.contract);
    if (request.localStorageId.length === 0) {
      throw hostedError("EMBEDDED_INVALID_ARGUMENT", "An upload's localStorageId is empty.");
    }
    const principal = await Principal.open(ctx);
    const identity = principal?.key;
    if (request.partition !== (identity ?? EMBEDDED_UNAUTHENTICATED_IDENTITY_KEY))
      return { unbound: true };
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
      if (request.sealed !== false && !/^[0-9a-f]{16}$/.test(request.sealed)) {
        throw hostedError(
          "EMBEDDED_INVALID_ARGUMENT",
          "An upload's sealed names its sender by 16 lowercase hex digits, or is false.",
        );
      }
      const bound = await ctx.runMutation(component.protocol.reserve, {
        request: { ...key, sha256: request.sha256, size: request.size, sealed: request.sealed },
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
          /** docs/spec/files/storage.yaml, Digest */
          sha256: Hex.encode(unbase64(stored.sha256)),
          size: stored.size,
          creationTime: stored._creationTime,
          ...(principal === undefined ? {} : { user: principal.name }),
        },
        epoch: request.epoch,
      }),
    };
  }

  /** {@link Seeded} */
  private async open(ctx: Ctx, request: Extract<Request, { kind: "open" }>): Promise<OpenAnswer> {
    wireContractId(request.contract);
    return { fields: await Settle.seed(ctx, this.installation, request.fields) };
  }
}
