import { tmpdir } from "node:os";
import { join } from "node:path";
import { fileURLToPath } from "node:url";
import type { TestProjectInlineConfiguration } from "vitest/config";

const shuffledSequence = { seed: 20260829, shuffle: true } as const;
const browserDemoRoot = fileURLToPath(new URL("../../../../demos/browser/vite", import.meta.url));

/**
 * Files whose evidence runs only when an environment variable names its size or report. A default
 * lane runs everything it holds, so they live in the opt-in `cost` lane, which supplies the
 * variables and runs every test in them.
 */
const costFiles = ["tests/unit/merge/admission-cost.ts", "tests/server/hosted-cost.ts"];

const unitProject = {
  test: {
    environment: "node",
    exclude: ["tests/unit/**/*.fixture.ts", ...costFiles],
    include: ["tests/unit/**/*.ts"],
    name: "unit",
    sequence: shuffledSequence,
    setupFiles: ["tests/testkit/matchers.ts"],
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
    setupFiles: ["tests/testkit/matchers.ts"],
    testTimeout: 15_000,
  },
} satisfies TestProjectInlineConfiguration;

const runtimeProject = {
  test: {
    environment: "node",
    include: ["tests/runtime/**/*.ts"],
    name: "runtime",
    sequence: shuffledSequence,
    setupFiles: ["tests/testkit/matchers.ts"],
    testTimeout: 15_000,
  },
} satisfies TestProjectInlineConfiguration;

const serverProject = {
  test: {
    environment: "node",
    exclude: costFiles,
    include: ["tests/server/**/*.ts"],
    name: "server",
    sequence: shuffledSequence,
    setupFiles: ["tests/testkit/matchers.ts"],
  },
} satisfies TestProjectInlineConfiguration;

const surfaceProject = {
  test: {
    environment: "node",
    include: ["tests/surface/**/*.ts"],
    name: "surface",
    sequence: shuffledSequence,
  },
} satisfies TestProjectInlineConfiguration;

export const remoteProject = {
  test: {
    environment: "node",
    fileParallelism: false,
    globalSetup: ["tests/testkit/remote.ts"],
    include: ["tests/remote/**/*.ts"],
    name: "remote",
    testTimeout: 70_000,
  },
} satisfies TestProjectInlineConfiguration;

export const demoProject = {
  test: {
    environment: "node",
    fileParallelism: false,
    globalSetup: ["tests/browser/demo.setup.ts"],
    hookTimeout: 180_000,
    include: ["tests/browser/demo.ts"],
    name: "demo",
    setupFiles: ["tests/testkit/matchers.ts"],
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
    setupFiles: ["tests/testkit/matchers.ts"],
    testTimeout: 600_000,
  },
} satisfies TestProjectInlineConfiguration;

export const costProject = {
  test: {
    env: {
      EMBEDDED_ADMISSION_COST: join(tmpdir(), "embedded-admission-cost.json"),
      EMBEDDED_HOSTED_COST_HEIGHTS: "256,1024",
    },
    environment: "node",
    fileParallelism: false,
    include: costFiles,
    name: "cost",
    setupFiles: ["tests/testkit/matchers.ts"],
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

export const causalProject = {
  test: {
    environment: "node",
    fileParallelism: false,
    include: ["tests/bench/causal.ts"],
    name: "causal",
    testTimeout: 1_800_000,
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

export const defaultProjectNames = [
  "unit",
  "demo-unit",
  "storage",
  "runtime",
  "server",
  "surface",
] as const;

export const defaultProjects = [
  unitProject,
  demoUnitProject,
  storageProject,
  runtimeProject,
  serverProject,
  surfaceProject,
];
