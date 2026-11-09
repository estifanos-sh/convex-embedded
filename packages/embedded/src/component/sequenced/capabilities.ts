import { ConvexError } from "convex/values";

import { stateRefused } from "../../contract/wire";
import { Hasher, Hex } from "../../lib/digest";
import { Keyed } from "../../lib/domain";
import { EmbeddedInvariantError } from "../../lib/error";
import type { QueryCtx } from "../server";
import { Stamp } from "../stamp";
import { Bytes } from "./bytes";
import { Secret } from "./secret";
import type { Capability } from "../../../../../docs/spec/fields/disclosure.yaml";
import type { Refused } from "../../../../../docs/spec/sync/reset.md";

export const CAPABILITY_CODES = ["capabilityMissing", "capabilityForeign"] as const;
export type CapabilityCode = (typeof CAPABILITY_CODES)[number];

/** A capability refusal as its `ConvexError` carries it. */
export type CapabilityRefusal = {
  code: "EMBEDDED_INVALID_ARGUMENT";
  refusal: CapabilityCode;
  message: string;
};

/** Bytes a capability or a handle keeps of its seal. */
const SEAL = 16;

/** {@link Capability} */
export class Capabilities {
  #caps: Hasher | undefined;

  /** `secret` is absent until the deployment's first field mints it. */
  constructor(private readonly secret: Uint8Array | undefined) {}

  /** {@link Refused}: refused unless the state is current and holds its secret. */
  static async open(this: void, db: QueryCtx["db"]): Promise<Capabilities> {
    await new Stamp(db).ensure();
    const secret = await Secret.find(db);
    if (secret === undefined) throw stateRefused();
    return new Capabilities(secret);
  }

  get #secret(): Uint8Array {
    if (this.secret === undefined)
      throw new EmbeddedInvariantError("sequencer: no secret before a field");
    return this.secret;
  }

  cap(identity: string | undefined, field: string, upTo: bigint): string {
    return Hex.encode(
      (this.#caps ??= Hasher.keyed(Keyed.CAPABILITY, this.#secret))
        .copy()
        .text(identity ?? "")
        .text(field)
        .fixed(Bytes.u64(upTo))
        .finish()
        .subarray(0, SEAL),
    );
  }

  handle(replicaId: string, counter: number): string {
    return Hex.encode(
      Hasher.keyed(Keyed.HANDLE, this.#secret)
        .text(replicaId)
        .fixed(Bytes.u64(counter))
        .finish()
        .subarray(0, SEAL),
    );
  }

  refusal(
    identity: string | undefined,
    field: string,
    upTo: bigint | undefined,
    cap: string | undefined,
  ): CapabilityCode | undefined {
    if (cap === undefined || upTo === undefined) return "capabilityMissing";
    if (this.secret === undefined) return "capabilityForeign";
    const expected = this.cap(identity, field, upTo);
    // Compared in constant time: how far a forged capability matches says nothing.
    let difference = expected.length ^ cap.length;
    for (let at = 0; at < expected.length; at += 1)
      difference |= expected.charCodeAt(at) ^ cap.charCodeAt(at);
    return difference === 0 ? undefined : "capabilityForeign";
  }

  check(
    identity: string | undefined,
    field: string,
    upTo: bigint | undefined,
    cap: string | undefined,
  ): bigint {
    const refusal = this.refusal(identity, field, upTo, cap);
    if (refusal !== undefined) throw new ConvexError(Capabilities.#refused(refusal));
    return upTo ?? 0n;
  }

  static #refused(this: void, refusal: CapabilityCode): CapabilityRefusal {
    return {
      code: "EMBEDDED_INVALID_ARGUMENT",
      refusal,
      message:
        refusal === "capabilityMissing"
          ? "no capability was handed"
          : "the capability is not this field's for its caller at its bound",
    };
  }
}
