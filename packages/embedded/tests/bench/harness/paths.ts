import { fileURLToPath } from "node:url";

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
