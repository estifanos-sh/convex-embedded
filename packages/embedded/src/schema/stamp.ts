import { Annotated } from "./meta";
import type { Drift } from "../../../../docs/engineering/size.yaml";

const stamp = /* @__PURE__ */ new Annotated<string>("convex-embedded:analysis");

/**
 * {@link Drift}: `manifest`, carrying beside it the JSON of the schema analysis the bundler wrote
 * with it, which `defineEmbedded` compares with the schema it is handed.
 */
export function stampManifest<const Manifest extends object>(
  manifest: Manifest,
  analysis: string,
): Manifest {
  return stamp.write<Manifest>(manifest, analysis);
}

/** The analysis JSON `manifest` was stamped with, or `undefined`. */
export function decodeStamp(manifest: unknown): string | undefined {
  const analysis: unknown = stamp.decode(manifest);
  return typeof analysis === "string" ? analysis : undefined;
}
