import { shuffledSequence } from "./sequence.js";

export const unitProject = {
  test: {
    environment: "node",
    include: ["tests/unit/**/*.ts"],
    name: "unit",
    sequence: shuffledSequence,
    setupFiles: ["tests/testkit/matchers.ts"],
  },
};
