import { ConvexError } from "convex/values";

import { stateRefused } from "../../contract/wire";
import { Seal } from "../../lib/seal";
import { EmbeddedInvariantError } from "../../lib/error";
import type { QueryCtx } from "../server";
import { Stamp } from "../stamp";
import { Secret } from "./secret";
import type { Reads } from "../chunked/store";
import { digest } from "../chunked/version";
import type { Capability, Compared } from "../../../../../docs/spec/fields/disclosure.yaml";
import type { Renewed } from "../../../../../docs/spec/fields/feeds.yaml";
import type { Refused } from "../../../../../docs/spec/sync/reset.md";

export const CAPABILITY_CODES = ["capabilityMissing", "capabilityForeign"] as const;
export type CapabilityCode = (typeof CAPABILITY_CODES)[number];

/** {@link Capability} */
type Row = { readonly table: string; readonly rowId: string; readonly name: string };

/** {@link Capability}, {@link Renewed} */
export type Bound =
  | { readonly kind: "refused"; readonly refusal: CapabilityCode }
  | { readonly kind: "renew" }
  | { readonly kind: "read"; readonly upTo: bigint };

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

  cap(identity: string | undefined, row: Row, upTo: bigint, disclosed: string): string {
    return (this.#caps ??= new Seal(this.#secret.caps)).cap(identity, row, upTo, disclosed);
  }

  refusal(
    identity: string | undefined,
    row: Row,
    upTo: bigint | undefined,
    cap: string | undefined,
  ): CapabilityCode | undefined {
    if (cap === undefined || upTo === undefined) return "capabilityMissing";
    if (this.secret === undefined) return "capabilityForeign";
    const expected = this.cap(identity, row, upTo, Seal.disclosed(cap));
    /** {@link Compared} */
    let difference = expected.length ^ cap.length;
    for (let at = 0; at < expected.length; at += 1)
      difference |= expected.charCodeAt(at) ^ cap.charCodeAt(at);
    return difference === 0 ? undefined : "capabilityForeign";
  }

  /** {@link Capability}, {@link Renewed} */
  async bound(
    reads: Pick<Reads, "head">,
    identity: string | undefined,
    row: Row,
    asked: {
      readonly field: string;
      readonly cap?: string;
      readonly upTo?: bigint;
      readonly value: unknown;
    },
  ): Promise<Bound> {
    const { field, cap, upTo, value } = asked;
    if (cap === undefined || upTo === undefined)
      return { kind: "refused", refusal: "capabilityMissing" };
    const refusal = this.refusal(identity, row, upTo, cap);
    if (refusal !== undefined) return { kind: "refused", refusal };
    if (Seal.disclosed(cap) !== digest(value)) return { kind: "renew" };
    const at = (await reads.head(field))?.at;
    return typeof at === "bigint" && at > upTo ? { kind: "renew" } : { kind: "read", upTo };
  }

  check(
    identity: string | undefined,
    row: Row,
    upTo: bigint | undefined,
    cap: string | undefined,
  ): { readonly upTo: bigint; readonly disclosed: string } {
    const refusal = this.refusal(identity, row, upTo, cap);
    if (refusal !== undefined) throw new ConvexError(Capabilities.#refused(refusal));
    return { upTo: upTo ?? 0n, disclosed: Seal.disclosed(cap ?? "") };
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
