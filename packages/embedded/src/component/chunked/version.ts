/**
 * A field's version and the pair a reader compares (build5.md §2.1): a version is the control's
 * fold counter and 64 bits of that fold's own randomness, an identity compared for equality only,
 * so no version a device holds is ever issued again for another state, a snapshot restore's
 * included. The fold writes it into the control, and into the application row's `embedded` entry in
 * the same transaction only when the row's value or entry moved, the control keeping that entry as its
 * row version (docs/spec/fields/merge.yaml, Versioned); a page answers it with the row value's 16 B
 * digest.
 */
import { type Infer, v } from "convex/values";

import type {
  Reseeded,
  Unlanded,
  Cursor as CursorLaw,
} from "../../../../../docs/spec/fields/log.yaml";
import { Domain } from "../../lib/domain";
import { hashValue } from "../../lib/hash";

export const versionValidator = () => v.object({ counter: v.number(), nonce: v.string() });
export type Version = Infer<ReturnType<typeof versionValidator>>;

export const FIRST: Version = { counter: 0, nonce: "" };

/** {@link Unlanded} */
export const pairValidator = () =>
  v.object({
    control: v.optional(versionValidator()),
    row: v.optional(versionValidator()),
    seed: v.optional(v.string()),
  });
export type Pair = Infer<ReturnType<typeof pairValidator>>;

/** {@link CursorLaw} */
export const cursorValidator = () =>
  v.object({
    ts: v.int64(),
    seq: v.number(),
    through: v.optional(v.number()),
  });
export type Cursor = Infer<ReturnType<typeof cursorValidator>>;

export const UNFOLDED: Cursor = { ts: 0n, seq: -1 };

export const sameVersion = (a: Version | undefined, b: Version | undefined): boolean =>
  a === undefined || b === undefined ? a === b : a.counter === b.counter && a.nonce === b.nonce;

export const digest = (value: unknown): string => hashValue(Domain.PLAIN, value).slice(0, 32);

/** {@link Reseeded} */
export const reseeded = (from: Version, seed: string): Version => ({
  counter: from.counter + 1,
  nonce: hashValue(Domain.PLAIN, [from.counter, from.nonce, seed]).slice(0, 16),
});

/** {@link Reseeded} */
export const unseeded = (keyed: Version | undefined, seeded: Version | undefined): boolean =>
  keyed !== undefined &&
  seeded !== undefined &&
  (keyed.counter < seeded.counter ||
    (keyed.counter === seeded.counter && !sameVersion(keyed, seeded)));
