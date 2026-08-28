/**
 * The demo lane drives the built browser demo in a real browser against the workspace deployment,
 * so it needs no browser-mode runner of its own: Playwright is driven from Node and every artifact
 * it loads is already built. It is excluded from the default `vp test` gate because it depends on
 * a network deployment and a prior `vp run build:browser:vite`.
 */
export const demoProject = {
  test: {
    environment: "node",
    fileParallelism: false,
    globalSetup: ["tests/testkit/demo.ts"],
    hookTimeout: 180_000,
    include: ["tests/browser/demo.ts"],
    name: "demo",
    setupFiles: ["tests/testkit/matchers.ts"],
    testTimeout: 300_000,
  },
};
