import { mkdir, writeFile } from "node:fs/promises";
import { dirname, join } from "node:path";

import { ConvexHttpClient } from "convex/browser";
import { makeFunctionReference } from "convex/server";
import type { GenericId } from "convex/values";

import { Footprint } from "./linear/footprint";
import type { Row } from "./linear/measure";
import { Replica } from "./linear/replica";
import { ReclaimCheck, type Wire } from "./reclaim";
import type { Setting } from "./search";
import { Verdict } from "./verdict";
import type { Untyped } from "../../../docs/spec/sync/push.yaml";

const seed = makeFunctionReference<"mutation">("notes:seed");
const edit = makeFunctionReference<"mutation">("notes:edit");
const text = makeFunctionReference<"query">("notes:text");
const whole = makeFunctionReference<"query">("notes:whole");
const archive = makeFunctionReference<"query">("notes:archive");

/** Keystrokes typed offline, and the one of them whose record fails every call carrying it. */
const KEYS = 20;
const POISON = 12;
/** The first marker; every keystroke types one of its own. */
const MARKS = 0x4e00;

/**
 * The `untyped` product check: {@link Untyped}. One
 * device (on the addon, in this process) types `KEYS` keystrokes offline at the end of a note's
 * plain text, then reconnects, and its queue goes in one batch. A bench-only tamper of the frames
 * it sends (`linear/tamper.ts`, `poison`) fails, untyped, every push call carrying more than one
 * record (a failure that is no record's run, as a fold of the call's records that threw was) and
 * every call carrying the `POISON`th keystroke's record (one that is that record's): a record's own
 * run cannot fail its call untyped, since Convex hands a nested call's limit or throw to the push.
 *
 * The failed call's records go in halves, and the poisoned one alone, then as its stub, which the
 * deployment refuses `EMBEDDED_REJECTED`; the device archives what it showed. It passes when at
 * least one push failed (the injection reached the deployment) and at most the rule's bound did,
 * the first resent call carries at most half the typed records and one carries a record alone,
 * every other keystroke is in the deployment's text once, the poisoned one is not and its
 * after-image is archived, one record was answered rejected, and the device goes idle showing what
 * the deployment holds. It reports the pushes that failed, the batches sent and the records each
 * carried. With `thrown`, the calls are refused with a `ConvexError`. The device's idle is the
 * event it waits on; the run is bounded by `EMBEDDED_BENCH_GUARD_MS`. It writes
 * `PREFIX.backend.SCALE.untyped.json` and exits 1 when red.
 */
export class UntypedCheck {
  constructor(
    private readonly setting: Setting,
    private readonly thrown = false,
  ) {}

  async run(): Promise<void> {
    const { url, scale, out, stores, guardMs } = this.setting;
    let stage = "start";
    const name = this.thrown ? "thrown" : "untyped";
    const verdict = new Verdict(out, scale, name);
    const guard = setTimeout(
      () => verdict.fail(`the check stalled past its guard at ${stage}`),
      guardMs,
    );
    const hosted = new ConvexHttpClient(url);
    const failures: string[] = [];
    const started = performance.now();
    const run = crypto.randomUUID().slice(0, 8);
    stage = "seed";
    const [id] = (await hosted.mutation(seed, { run, count: 1 })) as GenericId<"notes">[];
    if (id === undefined) throw new Error("untyped: the seed made no note");
    const deployed = async () =>
      ((await hosted.query(text, { id, plain: true })) as string | null) ?? "";

    const keys = Array.from({ length: KEYS }, (_, at) => String.fromCodePoint(MARKS + at));
    const wire: Wire = { batches: [], outcomes: new Map() };
    const device = new Replica(join(stores, `untyped-${run}`, "store.db"), url, {
      taps: {
        sent: (message) => ReclaimCheck.sent(wire, message),
        received: (message) => ReclaimCheck.received(wire, message),
      },
      ...(keys[POISON] === undefined ? {} : { poison: keys[POISON] }),
      ...(this.thrown ? { throws: true } : {}),
    });
    const settles = () => device.idle().then(() => true);

    stage = "hold";
    await device.open(true);
    await device.hold(whole, { id }, (note) => note !== null);
    await new Promise<void>((resolve) => {
      device.watch<string | null>(text, { id, plain: true }, (answer) => {
        if (answer !== null) resolve();
      });
    });
    await settles();
    await device.close();

    stage = "offline";
    await device.open(false);
    let poisoned = "";
    for (const [at, ch] of keys.entries()) {
      const shown = ((await device.query(text, { id, plain: true })) as string | null) ?? "";
      const pos = Array.from(shown).length;
      await device.mutation(edit, { id, pos, remove: 0, text: ch, plain: true });
      if (at === POISON)
        poisoned = ((await device.query(text, { id, plain: true })) as string | null) ?? "";
    }
    await device.close();

    stage = "reconnect";
    const reconnected = performance.now();
    await device.open(true);
    const idle = await settles();
    const settledMs = performance.now() - reconnected;
    const final = await deployed();
    const shown = ((await device.query(text, { id, plain: true })) as string | null) ?? "";
    const archives = (await device.query(archive, { id, plain: true })) as string[];
    const { failed, error } = device.pushes;
    const batches = wire.batches.map((batch) => batch.records);
    await device.destroy();

    if (failed === 0) failures.push("no push failed: the poisoned record never failed its call");
    const bound = 1 + 2 * KEYS + 2 + Math.ceil(Math.log2(KEYS));
    if (failed > bound)
      failures.push(`${failed} pushes failed, past the ${bound} the halving rule allows`);
    if (batches[0] !== KEYS)
      failures.push(`the first push carried ${batches[0]} records, not the ${KEYS} typed`);
    const resent = batches[1];
    if (resent === undefined || resent > KEYS / 2)
      failures.push(
        `the failed call's records were resent in a call of ${resent}, not half of ${KEYS}`,
      );
    if (!batches.includes(1)) failures.push("no record went alone");
    const count = (ch: string) => Array.from(final).filter((held) => held === ch).length;
    for (const [at, ch] of keys.entries())
      if (at !== POISON && count(ch) !== 1)
        failures.push(`keystroke ${at} (${ch}) is in the deployment's text ${count(ch)} times`);
    if (count(keys[POISON] ?? "") !== 0) failures.push("the poisoned keystroke landed");
    if (!archives.includes(poisoned))
      failures.push("the poisoned keystroke's after-image is not archived");
    const rejected = wire.outcomes.get("rejected") ?? 0;
    if (rejected !== 1) failures.push(`${rejected} records were answered rejected, not 1`);
    if (shown !== final) failures.push("the device does not show what the deployment holds");
    if (this.thrown && /Request ID|\n\s+at |data=/.test(error ?? ""))
      failures.push(`the refusal's reason names more than the error's code and message: ${error}`);
    const ended = performance.now();

    const row: Row = {
      browser: "node",
      scale,
      subject: "embedded",
      workload: name,
      phase: "once",
      ops: KEYS,
      ms: ended - started,
      io: undefined,
      memory: { process: Footprint.read() },
    };
    const report = {
      browser: "node",
      rows: [row],
      timed: [(performance.timeOrigin + started) / 1000, (performance.timeOrigin + ended) / 1000],
      check: {
        pass: failures.length === 0,
        failures,
        root: "not exposed by the product",
        lost: failures.filter((failure) => failure.includes("0 times")).length,
        intended: { heads: 0, rejected: 1 },
        happened: { heads: wire.outcomes.get("head") ?? 0, rejected },
        cascade: { count: 0, records: 0, fraction: 0 },
        devices: [{ device: 0, idle, valuesMatch: shown === final }],
      },
      untyped: {
        failed,
        error,
        settledMs,
        batches,
        archived: archives.length,
        outcomes: Object.fromEntries(wire.outcomes),
      },
    };
    if (out !== undefined) {
      const written = `${out}.backend.${scale}.${name}.json`;
      await mkdir(dirname(written), { recursive: true });
      await writeFile(written, JSON.stringify(report, null, 2));
    }
    console.info(`check ${name}: ${JSON.stringify({ ...report.check, ...report.untyped })}`);
    clearTimeout(guard);
    process.exit(failures.length === 0 ? 0 : 1);
  }
}
