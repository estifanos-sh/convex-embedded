import { test } from "vitest";
import { commands } from "vitest/browser";

import type { Paired } from "./ab/pairs";
import { Table } from "./ab/table";
import type { Ask, Told } from "./ab/worker";
import workerUrl from "./ab/worker.ts?worker&url";

declare module "vitest/browser" {
  interface BrowserCommands {
    linearReportWrite(path: string, text: string): Promise<void>;
  }
}

declare const __AB_BENCH__: {
  readonly browser: string;
  readonly cases: readonly string[] | null;
  readonly rounds: number;
  readonly items: number;
  readonly out: string | null;
};

const config = __AB_BENCH__;

/** The A/B harness (`run.ts --race ab`) in one browser: every case in the store's own worker. */
test(`ab ${config.browser}`, async () => {
  const worker = new Worker(new URL(workerUrl, import.meta.url), { type: "module" });
  const rows: Paired[] = [];
  try {
    await new Promise<void>((resolve, reject) => {
      worker.addEventListener("message", (event: MessageEvent<Told>) => {
        const told = event.data;
        if (told.op === "row") {
          rows.push(told.row);
          console.info(Table.line(told.row));
        } else if (told.op === "done") resolve();
        else reject(new Error(told.error));
      });
      const ask: Ask = {
        host: config.browser,
        cases: config.cases,
        rounds: config.rounds,
        items: config.items,
      };
      worker.postMessage(ask);
    });
  } finally {
    worker.terminate();
  }
  if (config.out !== null)
    await commands.linearReportWrite(
      config.out,
      JSON.stringify({ host: config.browser, rows }, null, 2),
    );
  const failed = rows.filter((row) => row.error !== undefined);
  if (failed.length > 0)
    throw new Error(`A/B cases failed: ${failed.map((row) => row.case).join(", ")}`);
});
