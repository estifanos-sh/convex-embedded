import { crdtWasm } from "./wasm.js";

export const serverProject = {
  plugins: [crdtWasm()],
  test: {
    environment: "node",
    include: ["tests/server/**/*.ts"],
    name: "server",
    setupFiles: ["tests/testkit/matchers.ts"],
  },
};
