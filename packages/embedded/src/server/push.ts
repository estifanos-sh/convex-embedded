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
import { hostedError, peerRefused, replicaRefused } from "../lib/error";
import {
  contractValidator,
  decodeSentPush,
  type Forwarded,
  forwardedValidator,
  type Push as Pushing,
  type PushAnswer,
  pushAnswerValidator,
  type SentPush,
  sentPushValidator,
} from "./batch";
import type { Unreturned } from "../../../../docs/spec/sync/pages.yaml";
import type { Installation } from "./installation";
import { Lineages } from "./lineage";
import { Settles } from "./settles";
import { ensureReplicated } from "./query";
import { Principal } from "./principal";
import { Settle } from "./settle";
import { Transport } from "./transport";
import { Call } from "./call";
import { Meter } from "../component/meter";
import { LIMITS } from "../lib/limits";
import { Partition } from "../lib/partition";
import { DocumentSize } from "../lib/size";
import { Unpushed } from "../component/chunked/unpushed";
import type { Seeded } from "../../../../docs/spec/fields/log.yaml";
import type { Behind } from "../../../../docs/spec/storage/ids.md";
import type { Begin } from "../../../../docs/spec/sync/reset.md";
import type { Forward } from "../../../../docs/spec/sync/push.yaml";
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
      sealed: v.boolean(),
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
    /** {@link Forward} */
    v.object({
      kind: v.literal("forward"),
      replicaId: v.string(),
      /** docs/spec/storage/outbox.md, Twice */
      mutationId: v.string(),
      /** docs/spec/storage/outbox.md, Late */
      next: v.optional(v.number()),
      /** {@link PartitionedLane} */
      partition: v.string(),
      replicaRoot: v.optional(v.string()),
      contract: contractValidator(),
      /** docs/spec/fields/base.yaml, Restart */
      crossed: v.boolean(),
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
    v.object({ storageId: v.string(), url: v.union(v.string(), v.null()) }),
    v.object({ unbound: v.literal(true) }),
  );
type UploadAnswer = Infer<ReturnType<typeof uploadAnswerValidator>>;

/** {@link Wire} */
export const pushReturnsValidator = () =>
  v.union(
    pushAnswerValidator(),
    uploadAnswerValidator(),
    forwardedValidator(),
    v.object({ reclaimed: v.literal(true) }),
    openAnswerValidator(),
    v.null(),
  );

type Request = Infer<ReturnType<typeof pushRequestValidator>>;

type Ctx = GenericMutationCtx<GenericDataModel>;

export class Push {
  readonly mutation: RegisteredMutation<
    "public",
    { request: Request },
    Promise<PushAnswer | UploadAnswer | Forwarded | { reclaimed: true } | OpenAnswer | null>
  >;

  constructor(private readonly installation: Installation) {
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

  /** {@link CarriedLaw} */
  private async push(ctx: Ctx, sent: SentPush): Promise<PushAnswer> {
    const contractId = wireContractId(sent.contract);
    const request = decodeSentPush(sent);
    if (
      ReplicaName.decode(request.replicaId) === undefined ||
      ReplicaId.decode(request.replicaRoot) === undefined ||
      (request.retired ?? []).some((retired) => ReplicaName.decode(retired) === undefined)
    )
      throw replicaRefused();
    if (request.carried === true) Push.#carried(request);
    const { asks, ...pushed } = request;
    const { answer, root } = await Call.push(ctx, pushed, this.installation, contractId);
    if (asks === undefined) return answer;
    const identity = Principal.token(await ctx.auth.getUserIdentity());
    return { ...answer, asks: await this.#asked(ctx, root, identity, asks) };
  }

  /** {@link Unreturned} */
  async #asked(
    ctx: Ctx,
    root: string | undefined,
    identity: string,
    asks: NonNullable<Pushing["asks"]>,
  ): Promise<NonNullable<PushAnswer["asks"]>> {
    const slot = /^[0-9a-f]{32}$/;
    if (
      asks.written.some((ask) => !slot.test(ask.slot) || !/^[0-9a-f]{64}$/.test(ask.digest)) ||
      asks.released.some((released) => !slot.test(released)) ||
      (asks.sweep !== undefined && !/^[0-9a-f]{16}$/.test(asks.sweep)) ||
      (asks.past !== undefined && (asks.sweep === undefined || !slot.test(asks.past)))
    )
      throw hostedError("EMBEDDED_INVALID_ARGUMENT", "A push's asks are not slots and digests.");
    const unpaid = {
      written: 0,
      released: 0,
      swept: false,
      ...(asks.past === undefined ? {} : { past: asks.past }),
    };
    if (root === undefined) return unpaid;
    const row = DocumentSize.measure(
      { slot: "0".repeat(32), root, identity: Partition.encode(""), digest: "0".repeat(64) },
      LIMITS.longestId,
    );
    const meter = new Meter(ctx);
    const call = Meter.plus(Meter.LOAD, Meter.CALL);
    if (!(await meter.reserve(call))) return unpaid;
    const fits = await meter.count(Meter.ask(row), call);
    const written = asks.written.slice(0, fits);
    const released = asks.released.slice(0, fits - written.length);
    const paid = Meter.plus(call, Meter.times(Meter.ask(row), written.length + released.length));
    const sweeping = Meter.plus(paid, Meter.sweep(row));
    const rows =
      asks.sweep === undefined || !(await meter.reserve(sweeping))
        ? 0
        : await meter.count(Meter.swept(row), sweeping);
    if (written.length + released.length === 0 && rows === 0) return unpaid;
    const swept = await ctx.runMutation(this.installation.component.asks.write, {
      root,
      identity,
      written,
      released,
      ...(asks.sweep === undefined || rows === 0
        ? {}
        : {
            sweep: {
              tag: asks.sweep,
              rows,
              ...(asks.past === undefined ? {} : { past: asks.past }),
            },
          }),
    });
    const past = rows === 0 ? asks.past : swept.kind === "owed" ? swept.past : undefined;
    return {
      written: written.length,
      released: released.length,
      swept: swept.kind === "swept",
      ...(past === undefined ? {} : { past }),
    };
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
    const { record } = request;
    if (
      request.held !== undefined ||
      (record !== undefined &&
        (record.files.length > 0 || record.uploads.length > 0 || (record.held?.length ?? 0) > 0))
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
  ): Promise<Forwarded | { unbound: true } | { reclaimed: true }> {
    if (
      ReplicaName.decode(request.replicaId) === undefined ||
      ReplicaId.decode(request.replicaRoot ?? request.replicaId) === undefined
    )
      throw replicaRefused();
    const { next } = request;
    if (next !== undefined && (!Number.isSafeInteger(next) || next < 0))
      throw hostedError("EMBEDDED_INVALID_ARGUMENT", "A forward's next record is no counter.");
    wireContractId(request.contract);
    const identity = (await Principal.open(ctx))?.key;
    if (request.partition !== (identity ?? EMBEDDED_UNAUTHENTICATED_IDENTITY_KEY))
      return { unbound: true };
    const { functionName } = request;
    ensureReplicated(this.installation.manifest, functionName, "mutation");
    /** {@link Behind} */
    const { bound: authored } = await new Lineages(ctx, this.installation, {
      get: async (_table, id) => await ctx.db.get(id),
    }).bind({ bound: request.args });
    const forward = {
      replicaId: request.replicaId,
      mutationId: request.mutationId,
      crossed: request.crossed,
      ...(next === undefined ? {} : { next }),
    };
    try {
      return await ctx.runMutation(new Transport(functionName).reference<"mutation">(), {
        [Transport.FIELD]: { forward },
        [Transport.ARGS]: authored,
      });
    } catch (error) {
      // docs/spec/storage/outbox.md, Twice
      const unpush = Unpushed.decode(error);
      if (unpush?.kind === "forwarded") return { value: unpush.value };
      if (unpush?.kind === "reclaimed") return { reclaimed: true };
      throw error;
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
    const identity = (await Principal.open(ctx))?.key;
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
      const bound = await ctx.runMutation(component.protocol.reserve, {
        request: { ...key, sha256: request.sha256, size: request.size, sealed: request.sealed },
        epoch: request.epoch,
      });
      return bound === null
        ? { uploadUrl: await ctx.storage.generateUploadUrl() }
        : await Push.bound(ctx, bound);
    }
    const storageId = ctx.db.system.normalizeId("_storage", request.storageId);
    const stored = storageId === null ? null : await ctx.db.system.get("_storage", storageId);
    if (stored === null) {
      throw hostedError("EMBEDDED_INVALID_ARGUMENT", `File ${request.storageId} not found.`);
    }
    return await Push.bound(
      ctx,
      await ctx.runMutation(component.protocol.bind, {
        request: {
          ...key,
          storageId: stored._id,
          /** docs/spec/files/storage.yaml, Digest */
          sha256: Hex.encode(unbase64(stored.sha256)),
          size: stored.size,
          creationTime: stored._creationTime,
        },
        epoch: request.epoch,
      }),
    );
  }

  /** {@link Bind} */
  private static async bound(ctx: Ctx, storageId: string): Promise<UploadAnswer> {
    const id = ctx.db.system.normalizeId("_storage", storageId);
    return { storageId, url: id === null ? null : await ctx.storage.getUrl(id) };
  }

  /** {@link Seeded} */
  private async open(ctx: Ctx, request: Extract<Request, { kind: "open" }>): Promise<OpenAnswer> {
    wireContractId(request.contract);
    return { fields: await Settle.seed(ctx, this.installation, request.fields) };
  }
}
