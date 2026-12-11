import { decodeSerializedAnalysis, type SerializedAnalysis } from "./analysis";
import { Annotated } from "./meta";
import type { Drift } from "../../../../docs/engineering/size.yaml";
import type { Guarded } from "../../../../docs/spec/runtime/limits/transactions.yaml";

const stamp = /* @__PURE__ */ new Annotated<SerializedAnalysis>("convex-embedded:analysis");
const counted = /* @__PURE__ */ new Annotated<Readonly<Record<string, number>>>(
  "convex-embedded:contexts",
);

/** {@link Drift} {@link Guarded} */
export function stampManifest<const Manifest extends object>(
  manifest: Manifest,
  analysis: SerializedAnalysis,
  contexts?: Readonly<Record<string, number>>,
): Manifest {
  if (contexts !== undefined) counted.write(manifest, contexts);
  return stamp.write<Manifest>(manifest, analysis);
}

/** {@link Drift} */
export function decodeStamp(manifest: unknown): SerializedAnalysis | undefined {
  return decodeSerializedAnalysis(stamp.decode(manifest));
}

/** {@link Guarded} */
export function decodeContexts(manifest: unknown): Readonly<Record<string, number>> | undefined {
  const contexts = counted.decode(manifest);
  if (typeof contexts !== "object" || contexts === null) return undefined;
  return Object.values(contexts).every((reads) => typeof reads === "number") ? contexts : undefined;
}
