import { test } from "vitest";
import { commands } from "vitest/browser";

import { decodeTrace, type Row, type Trace } from "./merge/trace";
import type { Answer, Request } from "./merge/worker";
import workerUrl from "./merge/worker.ts?worker&url";

declare module "vitest/browser" {
  interface BrowserCommands {
    mergeTraceRead(path: string): Promise<string>;
    mergeMemory(): Promise<number | null>;
    linearReportWrite(path: string, text: string): Promise<void>;
  }
}

declare const __MERGE_BENCH__: {
  readonly browser: string;
  /** Each trace's decompressed file, named for the trace. */
  readonly traces: readonly string[];
  readonly engines: readonly string[];
  readonly out: string | null;
};

const config = __MERGE_BENCH__;

/** A worker answering one request at a time. */
class Lane {
  private readonly worker = new Worker(new URL(workerUrl, import.meta.url), { type: "module" });

  async ask(request: Request): Promise<Answer> {
    const answered = new Promise<Answer>((resolve) => {
      this.worker.addEventListener(
        "message",
        (event: MessageEvent<Answer>) => resolve(event.data),
        {
          once: true,
        },
      );
    });
    this.worker.postMessage(request);
    const reply = await answered;
    if (reply.op === "failed") throw new Error(reply.error);
    return reply;
  }

  close(): void {
    this.worker.terminate();
  }
}

async function race(engine: string, trace: Trace): Promise<Row> {
  const lane = new Lane();
  try {
    await lane.ask({ op: "open", engine, trace });
    const before = await commands.mergeMemory();
    const replayed = await lane.ask({ op: "replay" });
    const after = await commands.mergeMemory();
    const finished = await lane.ask({ op: "finish" });
    if (replayed.op !== "replayed" || finished.op !== "finished")
      throw new Error(`${engine} answered out of order`);
    const row: Row = {
      engine,
      trace: trace.name,
      host: config.browser,
      // A concurrent trace counts its events, as the native race does: an element each.
      patches:
        trace.txns === undefined
          ? trace.patches.length
          : trace.patches.reduce(
              (sum, [, remove, insert]) => sum + remove + Array.from(insert).length,
              0,
            ),
      chars: finished.chars,
      ...(finished.end === undefined ? {} : { end: finished.end }),
      applyMs: replayed.applyMs,
      updateMs: finished.updateMs,
      updateBytes: finished.updateBytes,
      residentBytes: before === null || after === null ? null : after - before,
      saveMs: finished.saveMs,
      saveBytes: finished.saveBytes,
      loadMs: finished.loadMs,
    };
    console.info(
      `${trace.name} ${engine}: ${((row.applyMs * 1000) / row.patches).toFixed(3)} µs/op`,
    );
    return row;
  } finally {
    lane.close();
  }
}

test(
  "editing traces through our merge engines, Diamond Types, Loro, Yjs and Automerge",
  async () => {
    const rows: Row[] = [];
    for (const path of config.traces) {
      const name = (path.split("/").at(-1) ?? path).replace(/\.json$/, "");
      const trace = decodeTrace(name, await commands.mergeTraceRead(path));
      if (trace === undefined) throw new Error(`${path} is not an editing trace`);
      // A concurrent trace's parents only the walker reads; the other engines replay one writer.
      const engines =
        trace.txns === undefined
          ? config.engines
          : config.engines.filter((engine) => engine === "walker");
      for (const engine of engines) rows.push(await race(engine, trace));
    }
    if (config.out !== null) {
      await commands.linearReportWrite(
        `${config.out}.${config.browser}.json`,
        JSON.stringify({ host: config.browser, rows }, null, 2),
      );
    }
  },
  6 * 60 * 60 * 1000,
);
