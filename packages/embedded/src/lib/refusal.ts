import type { Inadmissible, Storage } from "../../../../docs/spec/errors/codes.yaml";
/** {@link Inadmissible} */
export const ADMISSION_CODES = ["limitExceeded"] as const;

export type AdmissionCode = (typeof ADMISSION_CODES)[number];

/** {@link Storage} */
export const STORAGE_CODES = ["full"] as const;

/** {@link Storage} */
export type StorageCode = (typeof STORAGE_CODES)[number];
