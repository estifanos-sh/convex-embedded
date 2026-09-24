const encoder = new TextEncoder();

const registered = (text: string): Uint8Array => encoder.encode(`${text}\0`);

export const BUNDLE_FINGERPRINT = registered("convex-embedded/merge/bundle-fingerprint");
