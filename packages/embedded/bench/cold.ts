import { readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";

import { ConvexHttpClient } from "convex/browser";
import { makeFunctionReference } from "convex/server";

import { Replica } from "./linear/replica";
import type { Setting } from "./search";
import type { Start } from "../../../docs/spec/runtime/thread.yaml";

const SIZES = [64, 640] as const;

type Page = { page: unknown[]; isDone: boolean; continueCursor: string };

interface Counted {
  readonly opening: { readonly calls: number; readonly exchanges: number; readonly bytes: number };
  readonly showing: { readonly calls: number; readonly exchanges: number; readonly bytes: number };
  readonly crossed: { readonly messages: number; readonly bytes: number };
  readonly builtins: number;
  readonly undici: readonly string[];
}

/**
 * {@link Start}: the counted parts of a device's cold start at 64 and at 640 held rows. Its network
 * is held until the opening is counted, so the opening's turns are the store's own: a socket event
 * landing before the count would move a turn from showing into opening by timing alone.
 */
export class ColdCheck {
  constructor(private readonly setting: Setting) {}

  async run(): Promise<void> {
    const { url, stores, out, scale } = this.setting;
    const run = crypto.randomUUID().slice(0, 8);
    const hosted = new ConvexHttpClient(url);
    const paged = makeFunctionReference<"query">("watch:paged");
    const failures: string[] = [];
    const counted: Record<number, Counted> = {};
    for (const rows of SIZES) {
      const list = {
        run: `${run}:${rows}`,
        paginationOpts: { numItems: rows, cursor: null },
      };
      await hosted.mutation(makeFunctionReference<"mutation">("watch:seed"), {
        run: list.run,
        count: rows,
        bytes: 40,
      });
      const path = join(stores, `cold-${run}-${rows}`, "store.db");
      const first = new Replica(path, url);
      await first.open(true);
      await first.hold<Page>(paged, list, (page) => page.page.length === rows);
      await first.idle();
      await first.close();
      const device = new Replica(path, url, { held: true });
      await device.open(true);
      const opened = await device.calls();
      device.network.raise();
      await device.crossings(true);
      await device.hold<Page>(paged, list, (page) => page.page.length === rows);
      const crossed = await device.crossings(false);
      const shown = await device.calls();
      const builtins = await device.builtins();
      await device.idle();
      await device.close();
      counted[rows] = {
        opening: { calls: opened.calls, exchanges: opened.exchanges, bytes: opened.bytes },
        showing: {
          calls: shown.calls - opened.calls,
          exchanges: shown.exchanges - opened.exchanges,
          bytes: shown.bytes - opened.bytes,
        },
        crossed: { messages: crossed.messages, bytes: crossed.bytes },
        builtins: builtins.length,
        undici: builtins.filter((name) => name.includes("undici")),
      };
    }
    const [small, large] = [counted[SIZES[0]], counted[SIZES[1]]];
    if (small === undefined || large === undefined) throw new Error("cold: a size unmeasured");
    if (JSON.stringify(small.opening) !== JSON.stringify(large.opening))
      failures.push(
        `opening grew with the rows: ${JSON.stringify(small.opening)} then ${JSON.stringify(large.opening)}`,
      );
    if (large.undici.length > 0) failures.push(`the thread loaded ${large.undici.join(", ")}`);
    const worker = readFileSync(join(process.cwd(), "dist/node/worker.mjs"), "utf8");
    const imports = [...worker.matchAll(/^import\b[^;]*?from\s+"([^"]+)"/gm)].map(
      (match) => match[1] ?? "",
    );
    const foreign = imports.filter((name) => !name.startsWith("node:"));
    if (foreign.length > 0) failures.push(`the thread's module imports ${foreign.join(", ")}`);
    const report = {
      check: { pass: failures.length === 0, failures },
      counted,
      thread: { bytes: worker.length, imports: imports.length, foreign },
    };
    console.log(JSON.stringify(report, null, 2));
    if (out !== undefined)
      writeFileSync(`${out}.backend.${scale}.cold.json`, JSON.stringify(report));
    process.exit(failures.length === 0 ? 0 : 1);
  }
}
