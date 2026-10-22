/**
 * Why a write was refused by a bound it crossed, rather than by the application's handler: the
 * one admission refusal the device and the deployment share, an `EmbeddedError`'s `refusal` on the
 * device and a `ConvexError`'s `data.refusal` on the deployment.
 *
 * @public
 */
export const ADMISSION_CODES = ["limitExceeded"] as const;

/** The bound an `EMBEDDED_INADMISSIBLE` write crossed: `limitExceeded`. @public */
export type AdmissionCode = (typeof ADMISSION_CODES)[number];

/**
 * Why a sequenced read refused the capability it was handed (docs/laws/disclosure.md): none, one
 * the deployment did not mint for this identity, field and seq, or one minted at a seq the field's
 * log no longer keeps. Each is `EMBEDDED_INVALID_ARGUMENT`.
 *
 * @public
 */
export const CAPABILITY_CODES = [
  "capabilityMissing",
  "capabilityForeign",
  "capabilityStale",
] as const;

/** Why an `EMBEDDED_INVALID_ARGUMENT` sequenced read refused its capability. @public */
export type CapabilityCode = (typeof CAPABILITY_CODES)[number];
