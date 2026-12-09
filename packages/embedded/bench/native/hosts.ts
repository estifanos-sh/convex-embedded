import { ConvexEmbeddedClient } from "@estifanos-sh/convex-embedded/native";
import { makeFunctionReference } from "convex/server";

import native from "../../../platforms/react-native/specs/NativeConvexEmbedded";
import { MobileRuntime } from "../../src/native/runtime";
import { number, record } from "../../src/lib/record";

const LETTERS = "abcdefghijklmnopqrstuvwxyz";

/**
 * The sizes and seed every host runs (`HostsRun` here, `Probe.swift`'s `hosts` step and the
 * Kotlin bench's `HostsRun`): one constant set, so the three hosts' lines compare row for row.
 */
export const HOSTS = {
  seed: 20260924,
  keystrokes: 200,
  watched: 100,
  appends: 200,
  cards: 50,
  reads: 100,
} as const;

/** `cem_tally`'s eight counts (`crates/host/src/tally.rs`), read on the JavaScript thread. */
type Tally = readonly [number, number, number, number, number, number, number, number];

interface Read {
  tally: Tally;
  current: number;
  peak: number;
}

/**
 * The host comparison's React Native side (`diagnose.ts <ios|android> --hosts`): the package's
 * client over a fresh store, every workload of {@link HOSTS} in order, each logged under `mark` as
 * one line with its counted crossings, CPU split and per-operation times.
 */
export class HostsRun {
  constructor(
    private readonly host: string,
    private readonly mark: string,
  ) {}

  async run(path: string): Promise<void> {
    const opened = performance.now();
    const client = new ConvexEmbeddedClient(undefined, { path });
    const mutation = (name: string, args: Record<string, string | number>) =>
      client.mutation(makeFunctionReference<"mutation">(name), args);
    try {
      const before = HostsRun.read();
      // Opened here, so a refused open fails this run rather than reaching no handler.
      await client.open();
      await HostsRun.first(client, 1);
      this.line("open", 1, before, [(performance.now() - opened) * 1000]);
      const id = String(await mutation("notes:create", {}));
      let at = 0;
      const letter = () => LETTERS[(HOSTS.seed + at++) % LETTERS.length] ?? "a";
      await this.measure("keystroke", HOSTS.keystrokes, () =>
        mutation("notes:type", { id, text: letter() }),
      );
      await this.watched(client, id, letter);
      const list = String(await mutation("notes:create", {}));
      let n = 0;
      await this.measure("append", HOSTS.appends, () =>
        mutation("notes:append", { id: list, n: n++ }),
      );
      for (let card = 0; card < HOSTS.cards; card += 1)
        await mutation(
          "cards:seed",
          card % 2 === 0 ? { n: card, note: `note ${card}` } : { n: card },
        );
      await this.measure("page", HOSTS.reads, () => HostsRun.first(client, HOSTS.cards));
    } finally {
      await client.close();
      await MobileRuntime.open(native)
        .delete(path)
        .catch(() => undefined);
    }
  }

  /** Each keystroke timed from its call to the watch's answer holding it reaching this thread. */
  private async watched(client: ConvexEmbeddedClient, id: string, letter: () => string) {
    const watch = client.watchQuery(makeFunctionReference<"query">("notes:text"), { id });
    let wanted: { text: string | undefined; resolve: () => void } | undefined;
    const answer = () => {
      const value = watch.localQueryResult();
      return typeof value === "string" ? value : undefined;
    };
    const until = (text: string | undefined) =>
      new Promise<void>((resolve) => {
        const held = answer();
        if (held !== undefined && (text === undefined || held === text)) resolve();
        else wanted = { text, resolve };
      });
    const stop = watch.onUpdate(() => {
      const held = answer();
      if (wanted === undefined || held === undefined) return;
      if (wanted.text !== undefined && held !== wanted.text) return;
      const { resolve } = wanted;
      wanted = undefined;
      resolve();
    });
    try {
      await until(undefined);
      await this.measure("watched", HOSTS.watched, () => {
        const typed = letter();
        const next = (answer() ?? "") + typed;
        return Promise.all([
          client.mutation(makeFunctionReference<"mutation">("notes:type"), { id, text: typed }),
          until(next),
        ]);
      });
    } finally {
      stop();
    }
  }

  /**
   * `cards:page`'s first answer, its watch then stopped: the one read the Swift and Kotlin clients
   * have, which carry no one-shot query.
   */
  private static first(client: ConvexEmbeddedClient, limit: number): Promise<void> {
    return new Promise((resolve) => {
      const watch = client.watchQuery(makeFunctionReference<"query">("cards:page"), { limit });
      let stop: () => void = () => {};
      const answered = () => {
        if (watch.localQueryResult() === undefined) return false;
        stop();
        resolve();
        return true;
      };
      stop = watch.onUpdate(() => void answered());
      answered();
    });
  }

  private async measure(workload: string, ops: number, op: () => Promise<unknown>) {
    const samples: number[] = [];
    const before = HostsRun.read();
    for (let at = 0; at < ops; at += 1) {
      const started = performance.now();
      await op();
      samples.push((performance.now() - started) * 1000);
    }
    this.line(workload, ops, before, samples);
  }

  private line(workload: string, ops: number, before: Read, samples: number[]) {
    const after = HostsRun.read();
    const delta = (at: number) => (after.tally[at] ?? 0) - (before.tally[at] ?? 0);
    const sorted = [...samples].sort((a, b) => a - b);
    const quantile = (q: number) =>
      sorted[Math.min(sorted.length - 1, Math.floor(q * sorted.length))] ?? 0;
    console.log(
      `${this.mark} ${JSON.stringify({
        hosts: true,
        host: this.host,
        seed: HOSTS.seed,
        workload,
        ops,
        calls: delta(0),
        gives: delta(1),
        turns: delta(2),
        bytesIn: delta(3),
        bytesOut: delta(4),
        coreNs: delta(5),
        processNs: delta(6),
        threadNs: delta(7),
        medianUs: quantile(0.5),
        p90Us: quantile(0.9),
        memory: { current: after.current, peak: after.peak },
      })}`,
    );
  }

  private static read(): Read {
    const read = record(native?.memory());
    const tally = read?.tally;
    const current = number(read?.current);
    const peak = number(read?.peak);
    if (!Array.isArray(tally) || tally.length !== 8 || current === undefined || peak === undefined)
      throw new Error("the native module read no tally; is this a diagnostics build?");
    const counts = tally.map((count: unknown) => number(count) ?? 0);
    return {
      tally: [
        counts[0] ?? 0,
        counts[1] ?? 0,
        counts[2] ?? 0,
        counts[3] ?? 0,
        counts[4] ?? 0,
        counts[5] ?? 0,
        counts[6] ?? 0,
        counts[7] ?? 0,
      ],
      current,
      peak,
    };
  }
}
