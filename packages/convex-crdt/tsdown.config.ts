import { defineConfig } from "vite-plus/pack";

export default defineConfig({
  entry: {
    index: "src/index.ts",
    "test/bodycodec": "tests/support/bodycodec.ts",
    "test/bundle": "tests/support/bundle.ts",
    "test/conformance": "src/conformance.ts",
    "test/identity": "src/identity.ts",
  },
  format: "esm",
  dts: true,
});
