import { crdtWasm } from "./wasm.js";

export const storageProject = {
  plugins: [crdtWasm()],
  test: {
    environment: "node",
    fileParallelism: false,
    include: ["tests/storage/**/*.ts"],
    name: "storage",
    testTimeout: 15_000,
  },
};
