const encoder = new TextEncoder();

const registered = (text: string): Uint8Array<ArrayBuffer> => encoder.encode(`${text}\0`);

export const AUTHENTICATED_IDENTITY = registered("convex-embedded/merge/authenticated-identity");
export const UNAUTHENTICATED_IDENTITY = registered(
  "convex-embedded/merge/unauthenticated-identity",
);
export const CONTEXT = registered("convex-embedded/merge/context");
export const FIELD_LINEAGE_KEY = registered("convex-embedded/merge/field-lineage-key");
export const PROVISIONAL_FIELD_LINEAGE = registered(
  "convex-embedded/merge/provisional-field-lineage",
);
export const HOSTED_WRITER = registered("convex-embedded/merge/hosted-writer");
export const HOSTED_EFFECT = registered("convex-embedded/merge/hosted-effect");
