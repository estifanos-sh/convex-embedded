import { defineConfig } from "vite-plus";

import tsdownConfig from "./tsdown.config.js";

const rust = [
  "crates/**",
  "vendor/**",
  "Cargo.toml",
  "Cargo.lock",
  "rust-toolchain.toml",
  "config/**",
].map((pattern) => ({ pattern, base: "workspace" as const }));

export default defineConfig({
  pack: tsdownConfig,
  run: {
    tasks: {
      "build:ts": { command: "vp pack", input: [{ auto: true }, "!dist/**"] },
      // Cargo reads sources from a child process, so the inputs are listed rather than traced.
      native: {
        command: "node scripts/native.ts",
        env: ["CONVEX_EMBEDDED_NATIVE_FEATURES", "CARGO_PROFILE_RELEASE_CODEGEN_UNITS"],
        input: [
          ...rust,
          "scripts/native.ts",
          "src/contract/generated.ts",
          "src/storage/contract.ts",
        ],
        output: ["dist/native/**"],
      },
      wasm: {
        command: "node scripts/wasm.ts",
        dependsOn: ["build:ts"],
        env: ["CARGO_PROFILE_RELEASE_CODEGEN_UNITS"],
        input: [...rust, "scripts/wasm.ts"],
        output: ["dist/wasm/**"],
      },
      "wasm:testkit": {
        command: "node scripts/wasm.ts --testkit",
        dependsOn: ["build:ts"],
        env: ["CARGO_PROFILE_RELEASE_CODEGEN_UNITS"],
        input: [...rust, "scripts/wasm.ts"],
        output: ["dist/wasm-testkit/**"],
      },
    },
  },
});
