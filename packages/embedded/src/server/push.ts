import { v, type Infer } from "convex/values";
import {
  mutationGeneric,
  type GenericDataModel,
  type GenericMutationCtx,
  type RegisteredMutation,
} from "convex/server";

import { ReplicaId } from "../component/replicaid";
import { epochValidator } from "../component/sequenced/answers";
import { wireContractId } from "../contract/wire";
import { unbase64 } from "../lib/base64";
import { Hasher, Hex } from "../lib/digest";
import { Domain } from "../lib/domain";
import { EmbeddedError, hostedError, peerRefused, replicaRefused } from "../lib/error";
import { Reader } from "../lib/reader";
import { readPublic } from "../lib/sealed";
import { record as recordOf } from "../lib/record";
import {
  type Batch,
  type BatchAnswer,
  batchAnswerValidator,
  contractValidator,
  type Forwarded,
  forwardedValidator,
  decodeSentBatch,
  type SentBatch,
  sentBatchValidator,
} from "./batch";
import type { Installation } from "./installation";
import { Settles } from "./settles";
import { assertReplicated } from "./query";
import { Principal } from "./principal";
import { Settle } from "./settle";
import { Transport } from "./transport";
import { Call } from "./call";
import type { Seeded } from "../../../../docs/spec/fields/log.yaml";
import type { Begin } from "../../../../docs/spec/sync/reset.md";
import type { Forward } from "../../../../docs/spec/sync/push.yaml";
import type { Carried as CarriedLaw } from "../../../../docs/spec/mutations/admission.yaml";
import type { Members } from "../../../../docs/spec/sync/peers.yaml";
import type { Published } from "../../../../docs/spec/sync/seal.yaml";

/** {@link Seeded}, {@link Begin}, {@link Forward} */
const pushRequestValidator = () =>
  v.union(
    sentBatchValidator(),
    v.object({
      kind: v.literal("upload"),
      replicaId: v.string(),
      localStorageId: v.string(),
      sha256: v.string(),
      size: v.number(),
      contract: contractValidator(),
      epoch: epochValidator(),
    }),
    v.object({
      kind: v.literal("uploaded"),
      replicaId: v.string(),
      localStorageId: v.string(),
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
    /** {@link Members}: `proof` is `key`'s signature of its principal and itself. */
    v.object({
      kind: v.literal("directory"),
      contract: contractValidator(),
      replicaId: v.string(),
      key: v.bytes(),
      relay: v.optional(v.string()),
      proof: v.bytes(),
      published: v.bytes(),
    }),
    /** {@link Forward}: its root absent where it is the replica. */
    v.object({
      kind: v.literal("forward"),
      replicaId: v.string(),
      replicaRoot: v.optional(v.string()),
      contract: contractValidator(),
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
  v.union(v.object({ uploadUrl: v.string() }), v.object({ storageId: v.string() }));
type UploadAnswer = Infer<ReturnType<typeof uploadAnswerValidator>>;

type Request = Infer<ReturnType<typeof pushRequestValidator>>;

/** The endpoint as Convex names it in a refusal of its arguments. */
type Ctx = GenericMutationCtx<GenericDataModel>;

export class Push {
  readonly mutation: RegisteredMutation<
    "public",
    { request: Request },
    Promise<BatchAnswer | UploadAnswer | Forwarded | OpenAnswer | null>
  >;

  constructor(private readonly installation: Installation) {
    this.mutation = mutationGeneric({
      get args() {
        return { request: pushRequestValidator() };
      },
      get returns() {
        return v.union(
          batchAnswerValidator(),
          uploadAnswerValidator(),
          forwardedValidator(),
          openAnswerValidator(),
          v.null(),
        );
      },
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
  private async batch(ctx: Ctx, sent: SentBatch): Promise<BatchAnswer> {
    const contractId = wireContractId(sent.contract);
    const request = decodeSentBatch(sent);
    if (
      ReplicaId.decode(request.replicaId) === undefined ||
      ReplicaId.decode(request.replicaRoot) === undefined ||
      (request.retired ?? []).some((retired) => ReplicaId.decode(retired) === undefined)
    )
      throw replicaRefused();
    if (request.carried === true) Push.#carried(request);
    return await new Call(ctx, request, this.installation, contractId).run();
  }

  /**
   * {@link Members}: the caller's device row, once its key proves it holds its private half for
   * the caller's principal, which a row replayed under another principal's token does not.
   */
  private async list(ctx: Ctx, request: Extract<Request, { kind: "directory" }>): Promise<null> {
    const { replicaId, key, relay, proof, published } = request;
    if (ReplicaId.decode(replicaId) === undefined) throw replicaRefused();
    wireContractId(request.contract);
    const principal = (await Principal.open(ctx))?.key;
    if (principal === undefined) throw peerRefused("A signed-out device holds no directory row.");
    const held = new Uint8Array(key);
    const signed = new Hasher(Domain.DIRECTORY).text(principal).fixed(held).finish();
    if (held.length !== 32 || !(await Push.#proves(key, proof, signed.slice())))
      throw peerRefused("A device key's proof of possession does not hold.");
    const named = Push.#named(published);
    if (named === undefined) throw peerRefused("A device's public is no public layout.");
    await ctx.runMutation(this.installation.component.directory.write, {
      principal,
      key: Hex.encode(held),
      ...(relay === undefined ? {} : { relay }),
      replica: replicaId,
      published: { name: named, public: published },
    });
    return null;
  }

  /** {@link Published} */
  static #named(this: void, bytes: ArrayBuffer): string | undefined {
    const input = new Reader(new Uint8Array(bytes));
    try {
      const { suite, key } = readPublic(input);
      input.finish();
      const number = new Uint8Array(4);
      new DataView(number.buffer).setUint32(0, suite, true);
      return Hex.encode(new Hasher(Domain.SEAL_RECIPIENT).fixed(number).bytes(key).finish());
    } catch (error) {
      if (error instanceof EmbeddedError) return undefined;
      throw error;
    }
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
      // A key that is no point on the curve proves nothing.
      return false;
    }
  }

  /**
   * {@link CarriedLaw}: a carried batch names no answer or retired writer of the replica and holds no record with
   * files, uploads or held fields, whose call and fence are its author's device's.
   */
  static #carried(this: void, request: Batch): void {
    if (request.acked >= 0 || request.asked !== undefined || request.retired !== undefined)
      throw hostedError(
        "EMBEDDED_INVALID_ARGUMENT",
        "A carried batch names no `acked` or retired writer and asks no answers.",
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
        "A carried batch holds no record with files, uploads or held fields; its author pushes those.",
      );
  }

  /** {@link Forward} */
  private async forward(
    ctx: Ctx,
    request: Extract<Request, { kind: "forward" }>,
  ): Promise<Forwarded> {
    if (
      ReplicaId.decode(request.replicaId) === undefined ||
      ReplicaId.decode(request.replicaRoot ?? request.replicaId) === undefined
    )
      throw replicaRefused();
    wireContractId(request.contract);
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
    if (ReplicaId.decode(request.replicaId) === undefined) throw replicaRefused();
    wireContractId(request.contract);
    if (request.localStorageId.length === 0) {
      throw hostedError("EMBEDDED_INVALID_ARGUMENT", "An upload's localStorageId is empty.");
    }
    const identity = (await Principal.open(ctx))?.key;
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
    wireContractId(request.contract);
    return { fields: await Settle.seed(ctx, this.installation, request.fields) };
  }
}
