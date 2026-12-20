import { test } from "vitest";
import { commands } from "vitest/browser";

import type { Told } from "./slot/worker";
import workerUrl from "./slot/worker.ts?worker&url";

declare module "vitest/browser" {
  interface BrowserCommands {
    slotReportWrite(path: string, text: string): Promise<void>;
  }
}

declare const __SLOT_BENCH__: { readonly browser: string; readonly out: string | null };

const config = __SLOT_BENCH__;

/** The S1 gate (`run.ts --race gates --rows host --host browser`) in one browser, in the store's own worker. */
test(`slot ${config.browser}`, async () => {
  const worker = new Worker(new URL(workerUrl, import.meta.url), { type: "module" });
  try {
    const told = await new Promise<Told>((resolve) => {
      worker.addEventListener("message", (event: MessageEvent<Told>) => resolve(event.data));
      worker.addEventListener("error", (event) => resolve({ op: "failed", error: event.message }));
      worker.postMessage(config.browser);
    });
    if (told.op === "failed") throw new Error(told.error);
    for (const row of told.report.rows) console.info(JSON.stringify(row));
    if (config.out !== null)
      await commands.slotReportWrite(config.out, JSON.stringify(told.report, null, 2));
    if (told.report.failures.length > 0) throw new Error(told.report.failures.join("\n"));
  } finally {
    worker.terminate();
  }
});
