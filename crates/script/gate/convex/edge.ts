// Timers a query or mutation refuses, and what ends the function (several unhandled rejections
// are left out: Convex reports whichever its hash map yields first).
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
