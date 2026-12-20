import type { CapabilityRefused } from "../../../../docs/spec/fields/feeds.yaml";
import type { Inadmissible, Storage } from "../../../../docs/spec/errors/codes.yaml";
/** {@link Inadmissible} */
export const ADMISSION_CODES = ["limitExceeded"] as const;

export type AdmissionCode = (typeof ADMISSION_CODES)[number];

/** {@link CapabilityRefused} */
export const CAPABILITY_CODES = ["capabilityMissing", "capabilityForeign"] as const;

/** {@link CapabilityRefused} */
export type CapabilityCode = (typeof CAPABILITY_CODES)[number];

/** {@link Storage} */
export const STORAGE_CODES = ["full"] as const;

/** {@link Storage} */
export type StorageCode = (typeof STORAGE_CODES)[number];
