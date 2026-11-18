import type { Order } from "./worker";

declare global {
  /** Each report of the page's worker, handed to the check's process. */
  function relayedTold(report: unknown): Promise<void>;
  /** Hands the worker one of the check's orders. */
  var relayedOrder: (order: Order) => void;
}

const worker = new Worker(new URL("./worker.ts", import.meta.url), { type: "module" });
worker.addEventListener("message", (event: MessageEvent<unknown>) => void relayedTold(event.data));
globalThis.relayedOrder = (order) => worker.postMessage(order);
document.addEventListener("visibilitychange", () => {
  if (document.visibilityState === "visible") worker.postMessage({ kind: "visible" });
});
