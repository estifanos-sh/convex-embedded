import { crdtWasm } from "./wasm.js";

export const storageProject = {
  plugins: [crdtWasm()],
  test: {
    environment: "node",
    fileParallelism: false,
    include: ["tests/storage/**/*.ts"],
    name: "storage",
    setupFiles: ["tests/testkit/matchers.ts"],
    testTimeout: 15_000,
  },
};
