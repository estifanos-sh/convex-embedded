/** Which bound a `limitExceeded` refusal hit, so the fault names itself rather than a category. */
export type ValueMeter =
  | "valueNesting"
  | "arrayItems"
  | "objectEntries"
  | "referencedIdsPerOperation"
  | "referencedScalarsPerOperation"
  | "rangeMembers";

/**
 * Thrown while decoding and caught at each codec's boundary, so refusals stay values.
 *
 * The code is left generic because each codec owns its own vocabulary — an operation can refuse a
 * scalar offset the value codec has no word for — and the carrier has no reason to know them all.
 */
export class Refusal<Code extends string = string> extends Error {
  readonly code: Code;
  readonly meter?: ValueMeter;

  constructor(code: Code, meter?: ValueMeter) {
    super(code);
    this.code = code;
    this.meter = meter;
  }
}

// A function declaration rather than a const arrow: TypeScript only narrows on a never-returning
// call when it can see the signature that way, and every `if (x.status === "rejected") refuse(...)`
// below depends on that narrowing to reach the valid branch's fields.
export function refuse(code: string, meter?: ValueMeter): never {
  throw new Refusal(code, meter);
}

/**
 * Why an append was refused: an admission law, a frame no decoder reads, or bytes the application
 * did not authorize. Every ingest path answers the same attempt with the same code, and a rejected
 * settlement carries it as its durable disposition.
 */
export const ADMISSION_CODES = [
  "actorChain",
  "actorMismatch",
  "containerKindMismatch",
  "contextMismatch",
  "crossActorVisibility",
  "crossContainerReference",
  "declaredLengthMismatch",
  "dependencyCycle",
  "duplicateIdentity",
  "emptyGroup",
  "foreignEpoch",
  "foreignField",
  "intentMismatch",
  "invalidTextMarkRange",
  "invalidUtf8",
  "limitExceeded",
  "memberSchemaMismatch",
  "mixedVisibilityGroup",
  "nonCanonical",
  "noncausalReference",
  "ownerNotUnique",
  "ownershipCycle",
  "referenceKindMismatch",
  "requirementNotHeld",
  "scalarOffsetOverflow",
  "scalarOutOfRange",
  "selfDependency",
  "structuralIdentityNotLive",
  "targetNotLive",
  "trailingBytes",
  "truncated",
  "unadmitted",
  "unknownDependency",
  "unknownReference",
  "unknownTag",
  "zeroActor",
] as const;

/**
 * The admission law an inadmissible append broke: an `EmbeddedError`'s `refusal` on the device,
 * and a `ConvexError`'s `data.refusal` on the deployment.
 *
 * @public
 */
export type AdmissionCode = (typeof ADMISSION_CODES)[number];
