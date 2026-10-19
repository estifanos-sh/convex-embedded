import {
  embeddedManifest,
  embeddedSchema,
  localModules,
  modules,
  pack,
} from "virtual:convex-embedded";

import { mkdtempSync, symlinkSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";

import { unbase64 } from "../../src/lib/base64";
import { embeddedIdentity } from "virtual:convex-embedded/identity";

import { ICU_DATA } from "../../src/lib/icu";
import { packaged } from "../../src/lib/packaged";
import { Application } from "../../src/node/application";

/**
 * The bench's application, which this build carries as an application's own build would: its pack
 * placed in a directory of its own beside the package's ICU data.
 */
export function benchApplication(): Application {
  const { runtimeStoreSchema } = embeddedSchema;
  const schemaHash = runtimeStoreSchema.hash;
  if (schemaHash === undefined) throw new Error("the bench application has no schema hash");
  const data = packaged("icu", "icu.dat");
  if (data === undefined)
    throw new Error("the bench needs dist/icu/icu.dat: node scripts/build.ts icu");
  const dir = mkdtempSync(join(tmpdir(), "convex-embedded-bench-pack-"));
  for (const [file, bytes] of Object.entries(pack.files))
    writeFileSync(join(dir, file), unbase64(bytes));
  symlinkSync(data, join(dir, ICU_DATA.file));
  return new Application(
    {
      localModules,
      manifest: embeddedManifest,
      moduleGraphHash: embeddedIdentity.moduleGraphHash,
      modules,
      root: join(dir, pack.root),
      storeSchema: runtimeStoreSchema,
    },
    schemaHash,
  );
}
