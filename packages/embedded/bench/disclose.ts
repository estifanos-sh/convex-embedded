import { mkdir, writeFile } from "node:fs/promises";
import { dirname, join } from "node:path";

import { ConvexHttpClient } from "convex/browser";
import { makeFunctionReference } from "convex/server";
import type { GenericId } from "convex/values";

import { unbase64, unbase64url } from "../src/lib/base64";
import { record } from "../src/lib/record";
import { IndexKey } from "../src/server/key";
import { Footprint } from "./linear/footprint";
import type { Row } from "./linear/measure";
import { Replica } from "./linear/replica";
import type { Setting } from "./search";
import { Verdict } from "./verdict";
import type { Written } from "../../../docs/spec/mutations/settlement.yaml";
import type { Sealed, Stand } from "../../../docs/spec/sync/pages.yaml";

const seed = makeFunctionReference<"mutation">("titles:seed");
const annotate = makeFunctionReference<"mutation">("titles:annotate");
const move = makeFunctionReference<"mutation">("titles:move");
const ids = makeFunctionReference<"query">("titles:ids");
const shown = makeFunctionReference<"query">("titles:shown");

const SECRET = "alice's note body, which bob never reads";

/** The `n` of the row `titles:shown` filters out of the end of its page: no other row holds it. */
const HIDDEN = 7340033.25;

type Listed = { id: GenericId<"titles">; title: string }[];

interface Mover {
  answers: number;
  bytes: number;
  disclosed: number;
  dropped: number;
}

/** The span bounds received, their bytes, and the bounds and cursors naming the hidden row. */
interface Edge {
  bounds: number;
  bytes: number;
  named: number;
  cursors: number;
  answered: number;
  rows: number;
}

/**
 * The `disclose` product check ({@link Written}), stage `mover`: Bob's device moves Alice's note
 * with `titles:move`, a blind `patch`; no push answer carries her body, and his lists keep the note
 * and end as the deployment holds them. Stage `edge` ({@link Sealed}): Bob's device holds
 * `titles:shown`, whose page ends at a row it filters out; no span bound or cursor it receives,
 * nor its page's cursors ({@link Stand}), hold that row's `n` or `_id`. Writes `PREFIX.backend.SCALE.disclose.json`.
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

    stage = "edge";
    const edge = await this.edge(run, bounded);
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
    if (edge.seen !== 2) failures.push(`edge: bob's page shows ${edge.seen} titles, not 2`);
    if (edge.bounds === 0) failures.push("edge: bob's device received no span bound");
    if (edge.named > 0)
      failures.push(
        `edge: ${edge.named} of ${edge.bounds} span bounds bob received name the row the page filtered out`,
      );
    if (edge.cursors > 0)
      failures.push(
        `edge: ${edge.cursors} cursors bob received name the row the page filtered out`,
      );
    if (edge.answered > 0)
      failures.push(
        `edge: ${edge.answered} cursors of bob's page name the row the page filtered out`,
      );
    console.log(`disclose: ${JSON.stringify({ mover, hosted, edge })}`);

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
      edge,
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

  /** Bob's device holding a page of `titles:shown` over three titles, the last hidden. */
  private async edge(
    run: string,
    bounded: <T>(what: string, wait: Promise<T>) => Promise<T | undefined>,
  ): Promise<Edge & { seen: number | undefined }> {
    const { url, stores } = this.setting;
    const alice = new ConvexHttpClient(url);
    const of = `${run}:edge`;
    for (const [n, title] of [
      [0, "first"],
      [1, "second"],
      [HIDDEN, "hidden"],
    ] as const)
      await alice.mutation(seed, { run: of, n, title });
    const hidden = ((await alice.query(ids, { run: of })) as Listed).at(-1)?.id;
    if (hidden === undefined) throw new Error("disclose: the seed made no hidden note");
    await alice.mutation(annotate, { id: hidden, body: SECRET });
    const marks = [IndexKey.encode([HIDDEN]), IndexKey.encode([hidden])];
    const edge: Edge = { bounds: 0, bytes: 0, named: 0, cursors: 0, answered: 0, rows: 0 };
    const bob = new Replica(join(stores, `disclose-${run}-edge.db`), url, {
      taps: {
        sent: () => undefined,
        received: (text) => DiscloseCheck.spans(text, hidden, marks, edge),
      },
    });
    await bob.open(true);
    const page = await bounded(
      "bob's page",
      bob.until<{ page: unknown[]; continueCursor: string; splitCursor?: string | null }>(
        shown,
        { run: of, paginationOpts: { numItems: 3, cursor: null } },
        (answer) => answer.page.length > 0,
      ),
    );
    await bounded("bob idle", bob.idle());
    await bob.destroy();
    for (const cursor of [page?.continueCursor, page?.splitCursor])
      if (typeof cursor === "string" && DiscloseCheck.names(cursor, hidden)) edge.answered += 1;
    return { ...edge, seen: page?.page.length };
  }

  /** Counts the span bounds and cursors frame `text` carries, and those naming the hidden row. */
  private static spans(
    text: string,
    hidden: string,
    marks: readonly Uint8Array[],
    edge: Edge,
  ): void {
    const visit = (value: unknown): void => {
      if (Array.isArray(value)) {
        for (const item of value) visit(item);
        return;
      }
      const fields = record(value);
      if (fields === undefined) return;
      for (const [key, field] of Object.entries(fields)) {
        const bytes = record(field)?.$bytes;
        if ((key === "lo" || key === "hi" || key === "edge") && typeof bytes === "string") {
          const bound = unbase64(bytes);
          edge.bounds += 1;
          edge.bytes += bound.length;
          if (marks.some((mark) => DiscloseCheck.holds(bound, mark))) edge.named += 1;
        } else if (
          (key === "cursor" ||
            key === "endCursor" ||
            key === "continueCursor" ||
            key === "splitCursor") &&
          typeof field === "string" &&
          field.includes(hidden)
        )
          edge.cursors += 1;
        else if (key === "rowId" && field === hidden) edge.rows += 1;
        else visit(field);
      }
    };
    visit(JSON.parse(text));
  }

  private static names(cursor: string, hidden: string): boolean {
    const text = unbase64url(cursor);
    return text.includes(hidden) || text.includes(String(HIDDEN));
  }

  private static holds(bytes: Uint8Array, mark: Uint8Array): boolean {
    for (let at = 0; at + mark.length <= bytes.length; at += 1)
      if (mark.every((byte, offset) => bytes[at + offset] === byte)) return true;
    return false;
  }

  private static count(text: string, mover: Mover): void {
    if (record(JSON.parse(text))?.type !== "MutationResponse") return;
    mover.answers += 1;
    mover.bytes += text.length;
    mover.disclosed += (text.split(SECRET).length - 1) * SECRET.length;
  }
}
