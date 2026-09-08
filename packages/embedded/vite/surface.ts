import { shuffledSequence } from "./sequence.js";

export const surfaceProject = {
  test: {
    environment: "node",
    include: ["tests/surface/**/*.ts"],
    name: "surface",
    sequence: shuffledSequence,
  },
};
