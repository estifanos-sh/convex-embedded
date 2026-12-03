import { decodeSerializedAnalysis, type SerializedAnalysis } from "./analysis";
import { Annotated } from "./meta";
import type { Drift } from "../../../../docs/engineering/size.yaml";
import type { Guarded } from "../../../../docs/spec/runtime/limits/transactions.yaml";

const stamp = /* @__PURE__ */ new Annotated<SerializedAnalysis>("convex-embedded:analysis");
const counted = /* @__PURE__ */ new Annotated<Readonly<Record<string, number>>>(
  "convex-embedded:contexts",
);

/**
 * {@link Drift}: `manifest`, carrying beside it the schema analysis the bundler wrote with it, which `defineEmbedded` compares with the schema it is handed,
 * and the build's count of each module's context ({@link Guarded}), which its push holds back.
 */
export function stampManifest<const Manifest extends object>(
  manifest: Manifest,
  analysis: SerializedAnalysis,
  contexts?: Readonly<Record<string, number>>,
): Manifest {
  if (contexts !== undefined) counted.write(manifest, contexts);
  return stamp.write<Manifest>(manifest, analysis);
}

/** The analysis `manifest` was stamped with, or `undefined`. */
export function decodeStamp(manifest: unknown): SerializedAnalysis | undefined {
  return decodeSerializedAnalysis(stamp.decode(manifest));
}

/** The contexts `manifest` was stamped with, or `undefined`. */
export function decodeContexts(manifest: unknown): Readonly<Record<string, number>> | undefined {
  const contexts = counted.decode(manifest);
  if (typeof contexts !== "object" || contexts === null) return undefined;
  return Object.values(contexts).every((reads) => typeof reads === "number") ? contexts : undefined;
}
