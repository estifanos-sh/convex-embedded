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

import type { Reseeded, Unlanded } from "../../../../../docs/spec/fields/log.yaml";
import { Domain } from "../../lib/domain";
import { hashValue } from "../../lib/hash";

export const versionValidator = () => v.object({ counter: v.number(), nonce: v.string() });
export type Version = Infer<ReturnType<typeof versionValidator>>;

/** An unstarted field's version, its first state's. */
export const FIRST: Version = { counter: 0, nonce: "" };

/** What a call's row of a field keyed against: its chunk answer's control version and the row's
 * version that answer read (build5.md §2.5), and, where that answer named the field unstarted,
 * the {@link digest} of the row's value the device seeded it from ({@link Unlanded}). */
export const pairValidator = () =>
  v.object({
    control: v.optional(versionValidator()),
    row: v.optional(versionValidator()),
    seed: v.optional(v.string()),
  });
export type Pair = Infer<ReturnType<typeof pairValidator>>;

/** Rows past `(ts, seq)` are unfolded; of the first of them, the records through `through` are
 * folded already (build4.md §4, the `(row, counter)` cursor). */
export const cursorValidator = () =>
  v.object({
    ts: v.int64(),
    seq: v.number(),
    through: v.optional(v.number()),
  });
export type Cursor = Infer<ReturnType<typeof cursorValidator>>;

/** The cursor before a field's first row. */
export const UNFOLDED: Cursor = { ts: 0n, seq: -1 };

/** Whether two versions are one identity: both absent, or one counter and one nonce. */
export const sameVersion = (a: Version | undefined, b: Version | undefined): boolean =>
  a === undefined || b === undefined ? a === b : a.counter === b.counter && a.nonce === b.nonce;

/** The 16 B digest of a collaborative value as its row holds it. */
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
