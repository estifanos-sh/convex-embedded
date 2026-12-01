import { mkdirSync, writeFileSync } from "node:fs";
import { copyFile, mkdir, readdir, rm } from "node:fs/promises";
import { basename, dirname, join } from "node:path";

import { ConvexHttpClient } from "convex/browser";
import { makeFunctionReference } from "convex/server";

import type { Row } from "./verdict";
import { Replica } from "./linear/replica";
import type { Setting } from "./search";
import type { Followed } from "../../../docs/spec/fields/log.yaml";
import type { Held } from "../../../docs/spec/sync/pages.yaml";

const seed = makeFunctionReference<"mutation">("cards:seed");
const one = makeFunctionReference<"query">("cards:one");

/** How the device came back to settle its insert. */
type Case = "session" | "reopen" | "rotated";

/**
 * The `letgo` product check: {@link Followed} for a field of a row the device inserted offline. A
 * Node device cuts its network, inserts a card with a note, and comes back, in the same session
 * (`session`), after closing and reopening its store (`reopen`), or as a copy of itself restored
 * after a twin spent its counter, so its replica rotates and it holds the field before the insert
 * settles under the fresh replica (`rotated`): the insert settles to a hosted id, the note's row
 * lands, and the deployment and the reopened device, which holds the card by its watch
 * ({@link Held}), read one note. It writes
 * `PREFIX.backend.SCALE.letgo.json` and exits 1 when red.
 */
export class LetgoCheck {
  constructor(private readonly setting: Setting) {}

  async run(): Promise<void> {
    const { url, scale, out, stores, settleMs, guardMs } = this.setting;
    let stage = "open";
    const failures: string[] = [];
    const guard = setTimeout(() => {
      console.error(`letgo: stalled past its guard at ${stage}: ${JSON.stringify(failures)}`);
      process.exit(1);
    }, guardMs);
    const run = crypto.randomUUID().slice(0, 8);
    const hosted = new ConvexHttpClient(url);
    const notes: Record<Case, unknown> = {
      session: undefined,
      reopen: undefined,
      rotated: undefined,
    };
    const first = 2 ** 42 + Number.parseInt(run, 16) * 2;
    for (const [index, held] of (["session", "reopen", "rotated"] as const).entries()) {
      stage = held;
      const n = first + index * 8;
      const path = join(stores, `letgo-${run}`, `${held}.db`);
      const device = new Replica(path, url);
      await device.open(true);
      await device.idle();
      if (held === "rotated") {
        stage = "rotated: twin";
        const copied = join(stores, `letgo-${run}`, "copy", "rotated.db");
        await device.close();
        await LetgoCheck.files(path, copied);
        await device.open(true);
        await device.mutation(seed, { n: n + 1 });
        await device.idle();
        await device.close();
        await LetgoCheck.files(copied, path);
        stage = "rotated: restored";
        await device.open(false);
        await device.mutation(seed, { n: n + 2 });
        await device.mutation(seed, { n: n + 3 });
      } else {
        device.network.cut();
        await device.replication(({ status }) => status !== "online");
      }
      await device.mutation(seed, { n, note: "hello" });
      stage = `${held}: settle`;
      if (held !== "session") {
        await device.close();
        await device.open(true);
      } else device.network.raise();
      let timer: ReturnType<typeof setTimeout> | undefined;
      const idle = await Promise.race([
        device.idle().then(() => true),
        new Promise<false>((resolve) => {
          timer = setTimeout(() => resolve(false), settleMs);
        }),
      ]);
      clearTimeout(timer);
      if (!idle)
        failures.push(
          `${held}: not idle within ${settleMs} ms: ${device.fault ?? JSON.stringify(device.state())}`,
        );
      const settled = await device.hold<{ note: string | null } | null>(one, { n }, () => true);
      if (settled?.note !== "hello")
        failures.push(
          `${held}: the device's held page reads ${JSON.stringify(settled)} of the note`,
        );
      const once = (await device.query(one, { n })) as { note: string | null } | null;
      if (once?.note !== "hello")
        failures.push(`${held}: the device's one-shot read online answers ${JSON.stringify(once)}`);
      const deployed = (await hosted.query(one, { n })) as { note: string | null } | null;
      notes[held] = deployed?.note;
      if (deployed?.note !== "hello")
        failures.push(`${held}: the deployment holds ${JSON.stringify(deployed)} of the note`);
      await device.close();
      await device.open(false);
      const local = (await device.query(one, { n })) as { note: string | null } | null;
      if (local?.note !== "hello")
        failures.push(
          `${held}: the reopened device reads ${JSON.stringify(local)} of the note, ${JSON.stringify(settled)} before it closed`,
        );
      await device.destroy();
    }
    clearTimeout(guard);
    const row: Row = {
      browser: "node",
      scale,
      workload: "letgo",
      ops: 3,
    };
    const report = {
      browser: "node",
      rows: [row],
      scale,
      counts: { notes },
      check: { pass: failures.length === 0, failures },
    };
    if (out !== undefined) {
      const at = `${out}.backend.${scale}.letgo.json`;
      mkdirSync(dirname(at), { recursive: true });
      writeFileSync(at, JSON.stringify(report, null, 2));
    }
    console.log(JSON.stringify(report.counts), JSON.stringify(failures));
    process.exit(failures.length === 0 ? 0 : 1);
  }

  /** Copies the store at `from`, with every file its engine keeps beside it, over `to`'s. */
  static async files(from: string, to: string): Promise<void> {
    await mkdir(dirname(to), { recursive: true });
    for (const entry of await readdir(dirname(to)))
      if (entry.startsWith(basename(to))) await rm(join(dirname(to), entry), { force: true });
    for (const entry of await readdir(dirname(from)))
      if (entry.startsWith(basename(from)))
        await copyFile(
          join(dirname(from), entry),
          join(dirname(to), entry.replace(basename(from), basename(to))),
        );
  }
}
