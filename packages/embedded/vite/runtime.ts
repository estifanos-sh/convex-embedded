import { crdtWasm } from "./wasm.js";

export const runtimeProject = {
  plugins: [crdtWasm()],
  test: {
    environment: "node",
    include: ["tests/runtime/**/*.ts"],
    name: "runtime",
    testTimeout: 15_000,
  },
};
