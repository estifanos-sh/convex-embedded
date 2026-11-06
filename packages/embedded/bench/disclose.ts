import { mkdir, writeFile } from "node:fs/promises";
import { dirname, join } from "node:path";

import { ConvexHttpClient } from "convex/browser";
import { makeFunctionReference } from "convex/server";
import type { GenericId } from "convex/values";

import { record } from "../src/lib/record";
import { Footprint } from "./linear/footprint";
import type { Row } from "./linear/measure";
import { Replica } from "./linear/replica";
import type { Setting } from "./search";
import { Verdict } from "./verdict";
import type { Written } from "../../../docs/spec/mutations/settlement.yaml";

const seed = makeFunctionReference<"mutation">("titles:seed");
const annotate = makeFunctionReference<"mutation">("titles:annotate");
const move = makeFunctionReference<"mutation">("titles:move");
const ids = makeFunctionReference<"query">("titles:ids");

const SECRET = "alice's note body, which bob never reads";

type Listed = { id: GenericId<"titles">; title: string }[];

interface Mover {
  answers: number;
  bytes: number;
  disclosed: number;
  dropped: number;
}

/**
 * The `disclose` product check ({@link Written}), stage `mover`: Bob's device moves Alice's note
 * with `titles:move`, a blind `patch`; no push answer carries her body, and his lists keep the note
 * and end as the deployment holds them. Writes `PREFIX.backend.SCALE.disclose.json`.
 */
export class DiscloseCheck {
  constructor(private readonly setting: Setting) {}

  async run(): Promise<void> {
    const { url, scale, out, stores, settleMs, guardMs } = this.setting;
    let stage = "start";
    const verdict = new Verdict(out, scale, "disclose");
    verdict.watch();
    const guard = setTimeout(
      () => verdict.fail(`the check stalled past its guard at ${stage}`),
      guardMs,
    );
    const alice = new ConvexHttpClient(url);
    const failures: string[] = [];
    const started = performance.now();
    const run = crypto.randomUUID().slice(0, 8);
    const to = `${run}:moved`;
    await alice.mutation(seed, { run, n: 0, title: "alice's note" });
    const [note] = ((await alice.query(ids, { run })) as Listed).map(({ id }) => id);
    if (note === undefined) throw new Error("disclose: the seed made no note");
    await alice.mutation(annotate, { id: note, body: SECRET });

    stage = "mover";
    const mover: Mover = { answers: 0, bytes: 0, disclosed: 0, dropped: 0 };
    const bob = new Replica(join(stores, `disclose-${run}-bob.db`), url, {
      taps: { sent: () => undefined, received: (text) => DiscloseCheck.count(text, mover) },
    });
    await bob.open(true);
    const bounded = async <T>(what: string, wait: Promise<T>): Promise<T | undefined> => {
      let timer: ReturnType<typeof setTimeout> | undefined;
      const late = new Promise<undefined>((resolve) => {
        timer = setTimeout(() => resolve(undefined), settleMs);
      });
      const answer = await Promise.race([wait.then((value) => ({ value })), late]);
      clearTimeout(timer);
      if (answer === undefined) failures.push(`${what}: no answer within ${settleMs} ms`);
      return answer?.value;
    };
    let source: Listed | undefined;
    let moved: Listed | undefined;
    let shown = false;
    const stops = [
      bob.watch<Listed>(ids, { run }, (answer) => (source = answer)),
      bob.watch<Listed>(ids, { run: to }, (answer) => {
        moved = answer;
        const holds = answer.some(({ id }) => id === note);
        if (shown && !holds) mover.dropped += 1;
        shown ||= holds;
      }),
    ];
    await bounded(
      "bob's lists",
      bob.until<Listed>(ids, { run }, (answer) => answer.some(({ id }) => id === note)),
    );
    await bounded("bob's move", bob.mutation(move, { id: note, run: to }));
    await bounded("bob idle", bob.idle());
    await bounded(
      "the moved list",
      bob.until<Listed>(ids, { run: to }, (answer) => answer.some(({ id }) => id === note)),
    );
    const hosted = {
      source: ((await alice.query(ids, { run })) as Listed).length,
      moved: ((await alice.query(ids, { run: to })) as Listed).length,
    };
    for (const stop of stops) stop();
    await bob.destroy();
    const ended = performance.now();
    clearTimeout(guard);

    if (mover.answers === 0) failures.push("mover: bob's device received no push answer");
    if (mover.disclosed > 0)
      failures.push(
        `mover: bob's push answers carried ${mover.disclosed} bytes of alice's body in ${mover.bytes}`,
      );
    if (mover.dropped > 0)
      failures.push(`mover: the moved list answered ${mover.dropped} times without the note`);
    if (hosted.source !== 0 || hosted.moved !== 1)
      failures.push(
        `mover: the deployment lists ${hosted.source} notes in alice's run and ${hosted.moved} in the moved one`,
      );
    if (source?.length !== 0 || moved?.length !== 1)
      failures.push(
        `mover: bob's lists end at ${source?.length ?? "loading"} and ${moved?.length ?? "loading"}, not 0 and 1`,
      );
    console.log(`disclose: ${JSON.stringify({ mover, hosted })}`);

    const row: Row = {
      browser: "node",
      scale,
      subject: "embedded",
      workload: "disclose",
      phase: "once",
      ops: 1,
      ms: ended - started,
      io: undefined,
      memory: { process: Footprint.read() },
    };
    const report = {
      browser: "node",
      rows: [row],
      timed: [(performance.timeOrigin + started) / 1000, (performance.timeOrigin + ended) / 1000],
      mover,
      hosted,
      check: {
        pass: failures.length === 0,
        failures,
        root: "not exposed by the product",
        lost: hosted.moved === 1 ? 0 : 1,
        intended: { heads: 0, rejected: 0 },
        happened: { heads: 0, rejected: 0 },
        cascade: { count: 0, records: 0, fraction: 0 },
        devices: [{ device: 0, idle: true, valuesMatch: failures.length === 0 }],
      },
    };
    for (const failure of failures) console.error(`disclose: ${failure}`);
    if (out !== undefined) {
      const path = `${out}.backend.${scale}.disclose.json`;
      await mkdir(dirname(path), { recursive: true });
      await writeFile(path, JSON.stringify(report, null, 2));
    }
    process.exit(failures.length === 0 ? 0 : 1);
  }

  private static count(text: string, mover: Mover): void {
    if (record(JSON.parse(text))?.type !== "MutationResponse") return;
    mover.answers += 1;
    mover.bytes += text.length;
    mover.disclosed += (text.split(SECRET).length - 1) * SECRET.length;
  }
}
