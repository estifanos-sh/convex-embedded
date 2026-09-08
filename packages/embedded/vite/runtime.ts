import { shuffledSequence } from "./sequence.js";

export const runtimeProject = {
  test: {
    environment: "node",
    include: ["tests/runtime/**/*.ts"],
    name: "runtime",
    sequence: shuffledSequence,
    setupFiles: ["tests/testkit/matchers.ts"],
    testTimeout: 15_000,
  },
};
