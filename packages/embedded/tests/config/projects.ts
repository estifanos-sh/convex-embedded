import { fileURLToPath } from "node:url";
import type { TestProjectInlineConfiguration } from "vitest/config";

const shuffledSequence = { shuffle: true } as const;
// `tool mutants --ts` maps each source line to the test files that execute it with this setup.
const coverage =
  process.env["EMBEDDED_COVERAGE"] === undefined ? [] : ["tests/testkit/coverage.setup.ts"];
const browserDemoRoot = fileURLToPath(new URL("../../../../demos/browser/vite", import.meta.url));

const unitProject = {
  test: {
    environment: "node",
    exclude: ["tests/unit/**/*.fixture.ts"],
    include: ["tests/unit/**/*.ts"],
    name: "unit",
    sequence: shuffledSequence,
    setupFiles: ["tests/testkit/matchers.ts", "tests/testkit/scratch.setup.ts", ...coverage],
  },
} satisfies TestProjectInlineConfiguration;

const demoUnitProject = {
  root: browserDemoRoot,
  test: {
    environment: "node",
    exclude: ["tests/**/*.fixture.ts", "tests/testkit/**"],
    include: ["tests/**/*.ts"],
    name: "demo-unit",
    sequence: shuffledSequence,
  },
} satisfies TestProjectInlineConfiguration;

const storageProject = {
  test: {
    environment: "node",
    fileParallelism: false,
    include: ["tests/storage/**/*.ts"],
    name: "storage",
    sequence: shuffledSequence,
    setupFiles: ["tests/testkit/matchers.ts", "tests/testkit/scratch.setup.ts", ...coverage],
    testTimeout: 15_000,
  },
} satisfies TestProjectInlineConfiguration;

const runtimeProject = {
  test: {
    environment: "node",
    include: ["tests/runtime/**/*.ts"],
    name: "runtime",
    sequence: shuffledSequence,
    setupFiles: ["tests/testkit/matchers.ts", "tests/testkit/scratch.setup.ts", ...coverage],
    testTimeout: 15_000,
  },
} satisfies TestProjectInlineConfiguration;

const serverProject = {
  test: {
    environment: "node",
    include: ["tests/server/**/*.ts"],
    name: "server",
    sequence: shuffledSequence,
    setupFiles: ["tests/testkit/matchers.ts", "tests/testkit/scratch.setup.ts", ...coverage],
  },
} satisfies TestProjectInlineConfiguration;

const surfaceProject = {
  test: {
    environment: "node",
    include: ["tests/surface/**/*.ts"],
    name: "surface",
    sequence: shuffledSequence,
    setupFiles: ["tests/testkit/scratch.setup.ts", ...coverage],
  },
} satisfies TestProjectInlineConfiguration;

export const remoteProject = {
  test: {
    environment: "node",
    fileParallelism: false,
    globalSetup: ["tests/testkit/remote.ts"],
    include: ["tests/remote/**/*.ts"],
    name: "remote",
    setupFiles: ["tests/testkit/scratch.setup.ts"],
    testTimeout: 70_000,
  },
} satisfies TestProjectInlineConfiguration;

export const demoProject = {
  test: {
    environment: "node",
    fileParallelism: false,
    globalSetup: ["tests/browser/demo.setup.ts"],
    hookTimeout: 180_000,
    include: [
      "tests/browser/demo.ts",
      "tests/browser/details.ts",
      "tests/browser/scroll.ts",
      "tests/browser/search.ts",
      "tests/browser/signlater.ts",
    ],
    name: "demo",
    setupFiles: ["tests/testkit/matchers.ts", "tests/testkit/scratch.setup.ts"],
    testTimeout: 300_000,
  },
} satisfies TestProjectInlineConfiguration;

export const gauntletProject = {
  test: {
    environment: "node",
    fileParallelism: false,
    globalSetup: ["tests/browser/demo.setup.ts"],
    hookTimeout: 180_000,
    include: ["tests/browser/gauntlet.ts"],
    name: "gauntlet",
    setupFiles: ["tests/testkit/matchers.ts", "tests/testkit/scratch.setup.ts"],
    testTimeout: 600_000,
  },
} satisfies TestProjectInlineConfiguration;

/**
 * The hosted cost table at the retained-history heights a profiling run sizes, and the push
 * plateau at the 8k groups it certifies at. The default server lane runs the same files at their
 * built-in sizes, so every counted gate in them holds there too.
 */
export const costProject = {
  test: {
    env: { EMBEDDED_HOSTED_COST_HEIGHTS: "256,1024", EMBEDDED_PLATEAU_GROUPS: "8000" },
    environment: "node",
    fileParallelism: false,
    include: ["tests/server/hosted-cost.ts", "tests/server/plateau.ts"],
    name: "cost",
    setupFiles: ["tests/testkit/matchers.ts", "tests/testkit/scratch.setup.ts"],
  },
} satisfies TestProjectInlineConfiguration;

export const soakProject = {
  test: {
    environment: "node",
    fileParallelism: false,
    globalSetup: ["tests/browser/demo.setup.ts"],
    hookTimeout: 180_000,
    include: ["tests/bench/soak.ts"],
    name: "soak",
    testTimeout: 3_600_000,
  },
} satisfies TestProjectInlineConfiguration;

export const walFenceProject = {
  test: {
    environment: "node",
    fileParallelism: false,
    include: ["tests/bench/wal-fence.ts"],
    name: "wal-fence",
  },
} satisfies TestProjectInlineConfiguration;

export const defaultProjects = [
  unitProject,
  demoUnitProject,
  storageProject,
  runtimeProject,
  serverProject,
  surfaceProject,
];
