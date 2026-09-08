import { shuffledSequence } from "./sequence.js";

export const serverProject = {
  test: {
    environment: "node",
    include: ["tests/server/**/*.ts"],
    name: "server",
    sequence: shuffledSequence,
    setupFiles: ["tests/testkit/matchers.ts"],
  },
};
