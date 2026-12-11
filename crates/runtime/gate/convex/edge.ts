// docs/spec/runtime/handlers.yaml, Action; docs/spec/runtime/engine.yaml, Gate
import { queryGeneric } from "convex/server";

import { answer } from "./lib.ts";

const row = (run: () => unknown) =>
  queryGeneric({
    args: {},
    handler: async () => {
      await run();
      return answer("done");
    },
  });

export const clearedTimeout = row(() => {
  clearTimeout(setTimeout(() => {}, 0));
});

export const timeoutAfterAwait = row(async () => {
  await null;
  setTimeout(() => {}, 0);
});

export const timeoutBadHandler = row(() => {
  setTimeout("x" as never, 0);
});

export const timeoutNoHandler = row(() => {
  setTimeout(undefined as never, 0);
});
