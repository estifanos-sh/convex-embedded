import { ConvexError, v } from "convex/values";

import { Hasher, Hex } from "../../lib/digest";
import { Keyed } from "../../lib/domain";
import { EmbeddedInvariantError } from "../../lib/error";
import type { QueryCtx } from "../server";
import type { Sealed } from "../../sequence/op";
import { Bytes } from "./bytes";
import { Secret } from "./secret";
import type { Capability } from "../../../../../docs/spec/fields/disclosure.yaml";
import type { Gone } from "../../../../../docs/spec/mutations/delete.yaml";
import type { Based } from "../../../../../docs/spec/mutations/admission.yaml";

/**
 * Why a sequenced read refused the capability it was handed: none, one this deployment did not
 * mint for this identity, field and seq, or one minted at a seq the field's log no longer keeps,
 * which only a fresh disclosure (a page that reads the field) replaces.
 */
export const CAPABILITY_CODES = [
  "capabilityMissing",
  "capabilityForeign",
  "capabilityStale",
] as const;
export type CapabilityCode = (typeof CAPABILITY_CODES)[number];

/** A capability as an answer hands it: the seq it names, and its seal. */
export const capabilityValidator = v.object({ seq: v.number(), cap: v.string() });

/** Bytes a capability or a handle keeps of its seal. */
const SEAL = 16;

/**
 * The deployment's capabilities and handles ({@link Capability}): `cap(I, F, s)` names what a
 * page or feed answer disclosed of field `F` to identity `I` at seq `s`, and `handle(R, c)` a
 * replica's settled record. Each is the deployment's keyed seal, so none can be forged and none
 * names anything another identity, field or replica could spend.
 */
export class Capabilities {
  #caps: Hasher | undefined;

  /** `secret` is absent until the deployment's first field mints it. */
  constructor(private readonly secret: Uint8Array | undefined) {}

  static async open(this: void, db: QueryCtx["db"]): Promise<Capabilities> {
    return new Capabilities(await Secret.find(db));
  }

  get #secret(): Uint8Array {
    if (this.secret === undefined)
      throw new EmbeddedInvariantError("sequencer: no secret before a field");
    return this.secret;
  }

  cap(identity: string | undefined, field: string, seq: number): string {
    return Hex.encode(
      (this.#caps ??= Hasher.keyed(Keyed.CAPABILITY, this.#secret))
        .copy()
        .text(identity ?? "")
        .text(field)
        .fixed(Bytes.u64(seq))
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

  /**
   * Why `cap` is not this deployment's for `identity`, `field` and `seq` at or past `floor`, below
   * which the log is gone and the disclosure with it; nothing when it is.
   */
  refusal(
    identity: string | undefined,
    field: string,
    seq: number,
    cap: string | undefined,
    floor = 0,
  ): CapabilityCode | undefined {
    if (cap === undefined) return "capabilityMissing";
    // A deployment that never minted its secret minted no capability: another's seal is foreign.
    if (this.secret === undefined) return "capabilityForeign";
    const expected = this.cap(identity, field, seq);
    // Compared in constant time: how far a forged capability matches says nothing.
    let difference = expected.length ^ cap.length;
    for (let at = 0; at < expected.length; at += 1)
      difference |= expected.charCodeAt(at) ^ cap.charCodeAt(at);
    if (difference !== 0) return "capabilityForeign";
    if (seq < floor) return "capabilityStale";
    return undefined;
  }

  /** Refuses `cap` with its typed refusal unless it is this deployment's (`refusal`). */
  check(
    identity: string | undefined,
    field: string,
    seq: number,
    cap: string | undefined,
    floor = 0,
  ): void {
    switch (this.refusal(identity, field, seq, cap, floor)) {
      case undefined:
        return;
      case "capabilityMissing":
        throw Capabilities.#refusal("capabilityMissing", "no capability was handed");
      case "capabilityForeign":
        throw Capabilities.#refusal(
          "capabilityForeign",
          "the capability is not this field's for its caller",
        );
      case "capabilityStale":
        throw Capabilities.#refusal(
          "capabilityStale",
          `the capability's seq ${seq} is below the field's log floor ${floor}; disclose it again`,
        );
    }
  }

  /** {@link Based} */
  based(
    identity: string | undefined,
    field: string,
    base: number,
    named: number | undefined,
    sealed: Sealed | undefined,
  ): void {
    if (named !== undefined && named !== base)
      throw Capabilities.#refusal(
        "capabilityForeign",
        `the push names base ${named} for a field its record writes at ${base}`,
      );
    if (sealed !== undefined && sealed.seq > base)
      throw Capabilities.#refusal(
        "capabilityForeign",
        `the capability's seq ${sealed.seq} is past the write's base ${base}`,
      );
    this.check(
      identity,
      field,
      sealed?.seq ?? base,
      sealed === undefined ? undefined : Hex.encode(sealed.seal),
    );
  }

  /** The refusal of a feed or open of `field` at `seq`, collected with its row ({@link Gone}). */
  static gone(this: void, field: string, seq: number) {
    return Capabilities.#refusal(
      "capabilityStale",
      `the field ${field} at seq ${seq} was collected with its row`,
    );
  }

  static #refusal(
    this: void,
    refusal: CapabilityCode,
    message: string,
  ): ConvexError<{
    code: "EMBEDDED_INVALID_ARGUMENT";
    refusal: CapabilityCode;
    message: string;
  }> {
    return new ConvexError({ code: "EMBEDDED_INVALID_ARGUMENT", refusal, message });
  }
}
