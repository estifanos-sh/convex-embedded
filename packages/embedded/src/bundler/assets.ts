import { Writer } from "../lib/writer";
import { writeSchema } from "../storage/call";
import { encodeSchema } from "../storage/shape";
import type { Bundle } from "./bundle";

/**
 * The three files a native host installs for `bundle`: the device pack, the device store's schema
 * as the core's binding encodes it, and the module graph hash. A toolchain front calls it through
 * `internal/assets`.
 */
export async function assets(
  bundle: Bundle,
): Promise<{ pack: Uint8Array; schema: Uint8Array; hash: string }> {
  const { pack } = await bundle.compile();
  const out = new Writer();
  writeSchema(out, encodeSchema(bundle.project.analysis.runtimeStoreSchema));
  return { pack: pack ?? new Uint8Array(0), schema: out.finish(), hash: bundle.moduleGraphHash };
}
