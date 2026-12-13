import { ConvexError } from "convex/values";

import { stateRefused } from "../../contract/wire";
import { Seal } from "../../lib/seal";
import { EmbeddedInvariantError } from "../../lib/error";
import type { QueryCtx } from "../server";
import { Stamp } from "../stamp";
import { Secret } from "./secret";
import type { Capability, Compared } from "../../../../../docs/spec/fields/disclosure.yaml";
import type { Refused } from "../../../../../docs/spec/sync/reset.md";

export const CAPABILITY_CODES = ["capabilityMissing", "capabilityForeign"] as const;
export type CapabilityCode = (typeof CAPABILITY_CODES)[number];

export type CapabilityRefusal = {
  code: "EMBEDDED_INVALID_ARGUMENT";
  refusal: CapabilityCode;
  message: string;
};

/** {@link Capability} */
export class Capabilities {
  #caps: Seal | undefined;

  constructor(private readonly secret: Secret | undefined) {}

  /** {@link Refused} */
  static async open(this: void, db: QueryCtx["db"]): Promise<Capabilities> {
    await new Stamp(db).ensure();
    const secret = await Secret.find(db);
    if (secret === undefined) throw stateRefused();
    return new Capabilities(secret);
  }

  get key(): ArrayBuffer | undefined {
    return this.secret?.caps.slice().buffer;
  }

  get #secret(): Secret {
    if (this.secret === undefined)
      throw new EmbeddedInvariantError("sequencer: no secret before a field");
    return this.secret;
  }

  cap(identity: string | undefined, field: string, upTo: bigint): string {
    return (this.#caps ??= new Seal(this.#secret.caps)).cap(identity, field, upTo);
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
    /** {@link Compared} */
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
