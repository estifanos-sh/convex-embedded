import { shuffledSequence } from "./sequence.js";

export const storageProject = {
  test: {
    environment: "node",
    fileParallelism: false,
    include: ["tests/storage/**/*.ts"],
    name: "storage",
    sequence: shuffledSequence,
    setupFiles: ["tests/testkit/matchers.ts"],
    testTimeout: 15_000,
  },
};
