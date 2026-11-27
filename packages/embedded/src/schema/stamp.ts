import { decodeSerializedAnalysis, type SerializedAnalysis } from "./analysis";
import { Annotated } from "./meta";
import type { Drift } from "../../../../docs/engineering/size.yaml";

const stamp = /* @__PURE__ */ new Annotated<SerializedAnalysis>("convex-embedded:analysis");

/**
 * {@link Drift}: `manifest`, carrying beside it the schema analysis the bundler wrote with it, which `defineEmbedded` compares with the schema it is handed.
 */
export function stampManifest<const Manifest extends object>(
  manifest: Manifest,
  analysis: SerializedAnalysis,
): Manifest {
  return stamp.write<Manifest>(manifest, analysis);
}

/** The analysis `manifest` was stamped with, or `undefined`. */
export function decodeStamp(manifest: unknown): SerializedAnalysis | undefined {
  return decodeSerializedAnalysis(stamp.decode(manifest));
}
