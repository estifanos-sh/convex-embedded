import { defineConfig } from "vite-plus";

import { defaultProjects } from "./packages/embedded/tests/config/projects.js";

const ignorePatterns = [
  ".agents/**",
  ".claude/**",
  "**/convex/_generated/**",
  "packages/embedded/src/component/_generated/**",
  "vendor/**",
];

// Cargo reads sources from a child process, so the Rust tasks list their inputs rather than trace them.
const rust = [
  "crates/**",
  "vendor/**",
  "protocol/**",
  "Cargo.toml",
  "Cargo.lock",
  "rust-toolchain.toml",
  "config/**",
];
const mutants = [...rust, "scripts/mutants.ts", ".cargo/mutants.toml", ".config/nextest.toml"];

export default defineConfig({
  fmt: {
    ignorePatterns,
  },
  lint: {
    ignorePatterns,
    options: { typeAware: true, typeCheck: true },
    overrides: [
      {
        files: ["packages/embedded/src/**"],
        rules: {
          "no-restricted-properties": [
            "error",
            { object: "Date", property: "now" },
            { object: "performance", property: "timeOrigin" },
          ],
        },
      },
      {
        files: [
          "packages/embedded/src/component/time.ts",
          "packages/embedded/src/lib/entropy.ts",
          "packages/embedded/src/lib/time.ts",
        ],
        rules: {
          "no-restricted-properties": "off",
        },
      },
    ],
  },
  run: {
    tasks: {
      // Each `&&` step caches on the files it reads, so an unchanged component skips contract
      // generation, codegen, and the package build. `dist/` is this task's output, never its input.
      "bindings:generate": {
        command:
          "node packages/embedded/scripts/contract.ts && convex codegen --component-dir packages/embedded/src/component --typecheck disable && vp run @estifanos-sh/convex-embedded#build:ts",
        input: [{ auto: true }, "!packages/embedded/dist/**"],
      },
      // The Shape rules `vp check` cannot express: `sgconfig.yml` lists them.
      shape: {
        command: "ast-grep scan",
        input: ["sgconfig.yml", ".ast-grep/**", "packages/*/src/**/*.ts"],
      },
      // `convex dev` resolves the component through `dist/` and only rebundles when its config
      // changes, so the touch runs on every invocation, cache hit or not.
      bindings: {
        command: "touch convex/convex.config.ts",
        cache: false,
        dependsOn: ["bindings:generate"],
      },
      // The working-copy change as a file the Rust tasks cache on, so a jj operation that leaves
      // the change's contents alone keeps them cached. Arguments reach `jj diff` (`-r <rev>`).
      change: {
        command: "mkdir -p target && jj diff --git > target/change.diff",
        cache: false,
      },
      "rust:affected": {
        command: "node scripts/affected.ts",
        dependsOn: ["change"],
        input: [...rust, "target/change.diff", "scripts/affected.ts", ".config/nextest.toml"],
      },
      "mutants:diff": {
        command: "node scripts/mutants.ts",
        dependsOn: ["change"],
        input: [...mutants, "target/change.diff"],
      },
      "mutants:module": {
        command: "node scripts/mutants.ts -f",
        input: mutants,
      },
      // What a lane runs before it reports; each step caches on its own inputs.
      verify:
        "vp run rust:affected && vp run mutants:diff && vp check && node packages/embedded/scripts/contract.ts --check",
    },
  },
  staged: {
    "*": "vp check --fix",
  },
  test: {
    fileParallelism: false,
    projects: defaultProjects,
    root: "packages/embedded",
  },
});
