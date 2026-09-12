import { fileURLToPath } from "node:url";

import { makeFunctionReference } from "convex/server";

const packageRootUrl = new URL("../../../", import.meta.url);

export const browserBenchOutPath = fileURLToPath(
  new URL("./tests/bench/.out/browser-realworld.json", packageRootUrl),
);
export const browserStartupBenchOutPath = fileURLToPath(
  new URL("./tests/bench/.out/browser-startup.json", packageRootUrl),
);
export const browserScaleBenchOutPath = fileURLToPath(
  new URL("./tests/bench/.out/browser-scale.json", packageRootUrl),
);
export const browserSeedPath = fileURLToPath(new URL("./tests/bench/seed.ts", packageRootUrl));
export const hostedScaleBenchOutPath = fileURLToPath(
  new URL("./tests/bench/.out/hosted-scale.json", packageRootUrl),
);
export const hostedReconnectVolumeBenchOutPath = fileURLToPath(
  new URL("./tests/bench/.out/hosted-reconnect-volume.json", packageRootUrl),
);
/**
 * `prefix` ranges over `slug`, never over `title`, so a caller tracking a row whose title a splice
 * has changed addresses it by `id`: the slug is fixed at create and stops matching the new title.
 */
export const listRootDocuments = makeFunctionReference<
  "query",
  { id?: string; limit?: number; prefix?: string },
  Array<{ _id: string; slug: string; title: string }>
>("documents:read");
