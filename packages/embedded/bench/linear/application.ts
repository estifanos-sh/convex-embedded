import {
  embeddedManifest,
  embeddedSchema,
  localModules,
  modules,
  pack,
} from "virtual:convex-embedded";

import { unbase64 } from "../../src/lib/base64";
import { embeddedIdentity } from "virtual:convex-embedded/identity";

import { ICU_DATA } from "../../src/lib/icu";
import { packaged } from "../../src/lib/packaged";
import { Application } from "../../src/node/application";

/** The bench's application, which this build carries as an application's own build would. */
export function benchApplication(): Application {
  const { runtimeStoreSchema } = embeddedSchema;
  const schemaHash = runtimeStoreSchema.hash;
  if (schemaHash === undefined) throw new Error("the bench application has no schema hash");
  const data = packaged("icu", "icu.dat");
  if (data === undefined)
    throw new Error("the bench needs dist/icu/icu.dat: node scripts/build.ts icu");
  return new Application(
    {
      data: { file: data, offset: 0, length: ICU_DATA.size },
      localModules,
      manifest: embeddedManifest,
      moduleGraphHash: embeddedIdentity.moduleGraphHash,
      modules,
      pack: unbase64(pack),
      storeSchema: runtimeStoreSchema,
    },
    schemaHash,
  );
}
