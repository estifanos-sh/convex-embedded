import { embeddedSchema, localModules, pack } from "virtual:convex-embedded";

import { join } from "node:path";

import { embeddedFunctions, embeddedIdentity } from "virtual:convex-embedded/identity";

import { Functions } from "../../src/client/described";
import { packaged } from "../../src/lib/packaged";
import { Application } from "../../src/node/application";

/**
 * The bench's application, which this build carries as an application's own build would: its pack
 * in the directory the packer wrote beside the generated contract.
 */
export function benchApplication(): Application {
  const { runtimeStoreSchema } = embeddedSchema;
  const schemaHash = runtimeStoreSchema.hash;
  if (schemaHash === undefined) throw new Error("the bench application has no schema hash");
  const data = packaged("icu", "icu.dat");
  if (data === undefined)
    throw new Error("the bench needs dist/icu/icu.dat: node tools/build.ts icu");
  const dir = join(data, "../../../bench/linear/convex/embedded.generated.pack");
  const functions = Functions.decode(embeddedFunctions);
  if (functions === undefined) throw new Error("the bench application has no function manifest");
  return new Application(
    {
      moduleGraphHash: embeddedIdentity.moduleGraphHash,
      schemaHash,
      icu: data,
      root: join(dir, pack.root),
    },
    functions,
    () => Promise.resolve(runtimeStoreSchema),
    localModules,
  );
}
