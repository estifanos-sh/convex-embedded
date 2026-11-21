import { Annotated } from "./meta";
import type { Drift } from "../../../../docs/engineering/size.yaml";
import type { Members } from "../../../../docs/spec/sync/peers.yaml";

const stamp = /* @__PURE__ */ new Annotated<string>("convex-embedded:analysis");
const relayed = /* @__PURE__ */ new Annotated<readonly string[]>("convex-embedded:relays");

/**
 * {@link Drift}: `manifest`, carrying beside it the JSON of the schema analysis the bundler wrote
 * with it, which `defineEmbedded` compares with the schema it is handed, and the relay URLs the
 * bundler's `peers.relays` lists, which the deployment hands its devices ({@link Members}).
 */
export function stampManifest<const Manifest extends object>(
  manifest: Manifest,
  analysis: string,
  relays: readonly string[] = [],
): Manifest {
  return relayed.write<Manifest>(stamp.write<Manifest>(manifest, analysis), relays);
}

/** The relay URLs `manifest` was stamped with, none when it was stamped with none. */
export function decodeRelays(manifest: unknown): readonly string[] {
  const relays: unknown = relayed.decode(manifest);
  return Array.isArray(relays) ? relays.filter((relay) => typeof relay === "string") : [];
}

/** The analysis JSON `manifest` was stamped with, or `undefined`. */
export function decodeStamp(manifest: unknown): string | undefined {
  const analysis: unknown = stamp.decode(manifest);
  return typeof analysis === "string" ? analysis : undefined;
}
