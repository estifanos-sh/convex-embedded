/**
 * The key of a client's package-internal handle: the upload path `UploadFetch` fulfils and the raw
 * store window the devtools panel edits. No entrypoint exports it. It is a registered symbol so
 * every bundled copy of the package (the devtools entry beside a platform entry) names the same
 * one.
 */
export const handle: unique symbol = Symbol.for("convex-embedded.handle");
