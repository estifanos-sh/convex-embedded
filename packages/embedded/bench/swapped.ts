import { mkdirSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";

import { makeFunctionReference } from "convex/server";

import { Queries, type QuerySource } from "../src/client/queries";
import { Transition as Turn } from "../src/lib/transition";
import { Footprint } from "./linear/footprint";
import type { Row } from "./linear/measure";
import { Replica } from "./linear/replica";
import type { Setting } from "./search";
import { Verdict } from "./verdict";
import type { Transition } from "../../../docs/spec/queries/watches.yaml";

const store = makeFunctionReference<"mutation">("attachments:store");
const list = makeFunctionReference<"query">("attachments:list");
const urls = makeFunctionReference<"query">("attachments:urls");

/** The files the device stores at once, each commit overlapping the decode of the one before. */
const FILES = 16;

function numbered(answer: unknown): number[] | undefined {
  if (!Array.isArray(answer)) return undefined;
  return answer.map((row: unknown) => Number(Object(row).n)).sort((a, b) => a - b);
}

/**
 * The `swapped` product check: {@link Transition} across a file-URL decode. One Node device,
 * offline, watches a run's rows (`attachments:list`) and the URLs of their files
 * (`attachments:urls`), two queries over the same rows, the second's answer waiting on its local
 * URLs to be minted before its subscribers are handed it. It stores {@link FILES} files, each sent a
 * macrotask after the last without waiting on it, so a commit's turn lands while the last one's
 * URLs are still minting. Every update
 * either watch is handed reads both: one where they number different rows (`mixed`) is red, and
 * so is a `watches` message from the store's thread that carries one query's answer without the
 * other's, a turn split across two messages.
 *
 * Last, the store ends (an error handed with no transition) while a value of the turn before is
 * staged behind a decode, as the host hands it: a read after the turn lands must answer the error
 * (`revived`), never the value the end superseded.
 *
 * Each wait is bounded by `EMBEDDED_CHECKS_SETTLE_MS` as a hang guard. It writes
 * `PREFIX.backend.SCALE.swapped.json` and exits 1 when red.
 */
export class SwappedCheck {
  constructor(private readonly setting: Setting) {}

  async run(): Promise<void> {
    const { scale, out, stores, settleMs, guardMs, url } = this.setting;
    const verdict = new Verdict(out, scale, "swapped");
    let stage = "open";
    const guard = setTimeout(
      () => verdict.fail(`the swapped check stalled past its guard at ${stage}`),
      guardMs,
    );
    const failures: string[] = [];
    const started = performance.now();
    const run = crypto.randomUUID().slice(0, 8);
    const bounded = async <T>(waited: Promise<T>, what: string): Promise<T | undefined> => {
      let timer: ReturnType<typeof setTimeout> | undefined;
      const answer = await Promise.race([
        waited,
        new Promise<undefined>((resolve) => {
          timer = setTimeout(() => {
            failures.push(`${what}: did not settle within ${settleMs} ms`);
            resolve(undefined);
          }, settleMs);
        }),
      ]);
      clearTimeout(timer);
      return answer;
    };

    const device = new Replica(join(stores, `swapped-${run}`, "store.db"), url);
    await device.open(false);
    const counts = { updates: 0, shown: 0, mixed: 0 };
    const examples: Array<{ list: number[]; urls: number[] }> = [];
    const stop = device.together(
      [
        { reference: list, args: { run } },
        { reference: urls, args: { run } },
      ],
      ([listed, located]) => {
        counts.updates += 1;
        const rows = numbered(listed);
        const files = numbered(located);
        if (rows === undefined || files === undefined) return;
        counts.shown += 1;
        if (rows.join() === files.join()) return;
        counts.mixed += 1;
        if (examples.length < 4) examples.push({ list: rows, urls: files });
      },
    );
    const holding = (count: number) =>
      Promise.all([
        device.until(list, { run }, (rows) => numbered(rows)?.length === count),
        device.until(urls, { run }, (rows) => numbered(rows)?.length === count),
      ]);
    await bounded(holding(0), "the empty run");

    stage = "stored";
    await device.crossings(true);
    const bytes = (n: number) => new TextEncoder().encode(`file ${n} of ${run}`).buffer;
    const stored: Array<Promise<unknown>> = [];
    for (let n = 0; n < FILES; n++) {
      stored.push(device.mutation(store, { run, n, bytes: bytes(n), type: "text/plain" }));
      await new Promise((next) => setImmediate(next));
    }
    await bounded(Promise.all(stored), "the stores committed");
    await bounded(holding(FILES), "both watches holding every file");
    const crossed = await device.crossings(false);
    stop();
    await device.close();
    const revived = SwappedCheck.ended();
    clearTimeout(guard);

    const split = 2 * crossed.watches - crossed.answers;
    if (counts.mixed > 0)
      failures.push(
        `${counts.mixed} of ${counts.shown} updates showed the rows and their URLs numbering different rows: ${JSON.stringify(examples)}`,
      );
    if (split > 0)
      failures.push(
        `${split} of ${crossed.watches} watches messages carried one query's answer without the other's`,
      );
    if (revived.reads > 0)
      failures.push(
        `${revived.reads} of ${revived.rounds} reads answered the value a store's end superseded`,
      );
    for (const failure of failures) console.error(`swapped: ${failure}`);
    const report = {
      ...counts,
      revived,
      watches: crossed.watches,
      answers: crossed.answers,
      split,
    };
    console.log(`swapped: ${JSON.stringify(report)}`);
    const row: Row = {
      browser: "node",
      scale,
      subject: "embedded",
      workload: "swapped",
      phase: "once",
      ops: FILES,
      ms: performance.now() - started,
      io: undefined,
      memory: { process: Footprint.read() },
    };
    if (out !== undefined) {
      const at = `${out}.backend.${scale}.swapped.json`;
      mkdirSync(dirname(at), { recursive: true });
      writeFileSync(
        at,
        JSON.stringify(
          {
            browser: "node",
            rows: [row],
            scale,
            counts: report,
            examples,
            check: { pass: failures.length === 0, failures },
          },
          null,
          2,
        ),
      );
    }
    process.exit(failures.length === 0 ? 0 : 1);
  }

  private static ended(): { rounds: number; reads: number } {
    const published: Array<(value: unknown, error: unknown, turn: Turn | undefined) => void> = [];
    const source: QuerySource = {
      subscribe: (_watch, _query, _args, publish) => {
        published.push(publish);
        return Promise.resolve(() => undefined);
      },
    };
    const rounds = 4;
    let reads = 0;
    for (let round = 0; round < rounds; round++) {
      const queries = new Queries(source);
      const watch = queries.watch(urls, { run: String(round) });
      watch.onUpdate(() => undefined);
      const publish = published[round];
      const turn = new Turn();
      publish?.(round, undefined, turn);
      publish?.(undefined, new Error("the store ended"), undefined);
      turn.end(undefined);
      try {
        watch.localQueryResult();
        reads += 1;
      } catch {}
    }
    return { rounds, reads };
  }
}
