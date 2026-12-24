/** docs/spec/fields/merge.yaml, Versioned */
import { type Infer, v } from "convex/values";

import type { Reseeded, Digested } from "../../../../../docs/spec/fields/log.yaml";
import { Domain } from "../../lib/domain";
import { ValueHasher, hashValue } from "../../lib/hash";

export const versionValidator = () => v.object({ counter: v.number(), nonce: v.string() });
export type Version = Infer<ReturnType<typeof versionValidator>>;

export const FIRST: Version = { counter: 0, nonce: "" };

/** {@link Digested} */
export const pairValidator = () =>
  v.object({
    control: v.optional(versionValidator()),
    row: v.optional(versionValidator()),
    seed: v.optional(v.string()),
  });
export type Pair = Infer<ReturnType<typeof pairValidator>>;

export const sameVersion = (a: Version | undefined, b: Version | undefined): boolean =>
  a === undefined || b === undefined ? a === b : a.counter === b.counter && a.nonce === b.nonce;

export const digest = (value: unknown): string => new ValueHasher().digest(value);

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
