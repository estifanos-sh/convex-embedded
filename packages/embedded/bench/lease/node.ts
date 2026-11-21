import { type ChildProcess, spawn } from "node:child_process";
import { mkdtempSync, rmSync, writeFileSync, writeSync } from "node:fs";
import { createRequire } from "node:module";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { createInterface } from "node:readline";

import { getTimerTime, getWallTime } from "../../src/lib/time";
import { Artifact } from "../../src/storage/artifact";
import type { CoreAddon } from "../../src/storage/loop";
import type { NativeArtifactStore } from "../../src/storage/native";
import type { Lease } from "../../../../docs/spec/storage/owner.yaml";

/** The key every store the gate opens is sealed under. */
const KEY = new Uint8Array(32).fill(5);

/** One process of the gate, opening the store at `path` through the addon's `Store`. */
class Opener {
  constructor(
    private readonly Store: NativeArtifactStore,
    private readonly path: string,
  ) {}

  /** The voluntary context switches the open's thread took, and the store it opened. */
  async open(): Promise<{ switches: number; store: CoreAddon }> {
    const before = process.resourceUsage().voluntaryContextSwitches;
    const store = await this.Store.open(
      this.path,
      crypto.getRandomValues(new Uint8Array(32)),
      KEY,
      getTimerTime(),
      getWallTime(),
    );
    return { switches: process.resourceUsage().voluntaryContextSwitches - before, store };
  }

  /** Holds the store open until the gate writes a line on its stdin, then closes it. */
  async hold(): Promise<void> {
    const { store } = await this.open();
    writeSync(1, "held\n");
    for await (const _ of createInterface({ input: process.stdin })) break;
    writeSync(1, "closing\n");
    await store.close(getTimerTime(), getWallTime());
  }

  /** Opens the store, written down before the open blocks and after it returns, and closes it. */
  async wait(): Promise<void> {
    writeSync(1, "opening\n");
    const { switches, store } = await this.open();
    writeSync(1, `opened ${switches}\n`);
    await store.close(getTimerTime(), getWallTime());
  }
}

/** A child process of the gate, each line it writes handed on as it arrives. */
class Child {
  private readonly lines: AsyncIterator<string>;
  /** Taken at the spawn, so an exit before the gate asks is not missed. */
  private readonly exit: Promise<number | null>;

  constructor(
    readonly process: ChildProcess,
    readonly heard: (line: string) => void,
  ) {
    if (process.stdout === null) throw new Error("lease: the child has no stdout");
    this.lines = createInterface({ input: process.stdout })[Symbol.asyncIterator]();
    this.exit = new Promise((resolve) => process.once("exit", resolve));
  }

  /** The next line the child writes, which the gate's order is read from. */
  async next(): Promise<string> {
    const line = await this.lines.next();
    if (line.done === true) throw new Error("lease: a child ended before its line");
    this.heard(line.value);
    return line.value;
  }

  /** Resolves on the child's exit, refusing a failed one. */
  async exited(): Promise<void> {
    const code = await this.exit;
    if (code !== 0) throw new Error(`lease: a child exited ${String(code)}`);
  }
}

/** What one round of the gate saw. */
interface Round {
  name: string;
  /** The lines both processes wrote, in the order they arrived. */
  order: string[];
  /** The waiter's voluntary context switches across its open. */
  switches: number;
  /** The processes the gate ran to their exit while the holder held the lease. */
  between: number;
}

/**
 * The `--race lease` gate on Node ({@link Lease}): a store opened by one process is opened by a
 * second, which waits in its open until the first closes, the close being the only event its wait
 * ends on. Each contended round holds the lease across a different number of other processes run
 * to their exit, and its waiter's open costs at most one voluntary context switch over an
 * uncontended open of a store that already exists, whatever the hold: the kernel's one wake on the
 * grant, where a poll would add one for each try.
 */
class LeaseGate {
  constructor(
    private readonly script: string,
    private readonly directory: string,
  ) {}

  async run(): Promise<{ rounds: Round[]; wakeups: number[]; failures: string[] }> {
    const alone = await this.alone();
    const rounds = [alone, await this.contended(0), await this.contended(3)];
    const failures: string[] = [];
    const wakeups = rounds.slice(1).map((round) => round.switches - alone.switches);
    for (const round of rounds.slice(1)) {
      const opening = round.order.indexOf("waiter opening");
      const closing = round.order.indexOf("holder closing");
      const opened = round.order.findIndex((line) => line.startsWith("waiter opened"));
      if (opening < 0 || closing < opening || opened < closing)
        failures.push(`${round.name}: the waiter's open did not span the holder's close`);
    }
    if (wakeups.some((wakeup) => wakeup > 1))
      failures.push(`a wait took more than one wakeup: ${wakeups.join(", ")}`);
    return { rounds, wakeups, failures };
  }

  private child(role: string, path: string, order: string[]): Child {
    return new Child(
      spawn(process.execPath, [this.script, role, path], {
        env: process.env,
        stdio: ["pipe", "pipe", "inherit"],
      }),
      (line) => order.push(`${role} ${line}`),
    );
  }

  /** An uncontended open of a store a first open created, which pays the files' creation. */
  private async alone(): Promise<Round> {
    const path = join(this.directory, "alone.store");
    await this.child("waiter", path, []).exited();
    const order: string[] = [];
    const waiter = this.child("waiter", path, order);
    await waiter.next();
    const opened = await waiter.next();
    await waiter.exited();
    return { name: "alone", order, switches: Number(opened.split(" ")[1]), between: 0 };
  }

  private async contended(between: number): Promise<Round> {
    const order: string[] = [];
    const path = join(this.directory, `held-${between}.store`);
    const holder = this.child("holder", path, order);
    await holder.next();
    const waiter = this.child("waiter", path, order);
    await waiter.next();
    for (let run = 0; run < between; run += 1)
      await new Child(
        spawn(process.execPath, ["-e", ""], { stdio: ["ignore", "pipe", "inherit"] }),
        () => {},
      ).exited();
    holder.process.stdin?.end("close\n");
    const [first, second] = await Promise.all([holder.next(), waiter.next()]);
    await Promise.all([holder.exited(), waiter.exited()]);
    const opened = [first, second].find((line) => line.startsWith("opened")) ?? "opened NaN";
    return { name: `held-${between}`, order, switches: Number(opened.split(" ")[1]), between };
  }
}

const addon = process.env.CONVEX_EMBEDDED_NATIVE;
if (addon === undefined) throw new Error("lease: CONVEX_EMBEDDED_NATIVE names no addon");
const [role, path] = process.argv.slice(2);
if (role !== undefined && path !== undefined) {
  const module: unknown = createRequire(import.meta.url)(addon);
  const opener = new Opener(Artifact.decode(module, addon).module.Store, path);
  await (role === "holder" ? opener.hold() : opener.wait());
} else {
  const directory = mkdtempSync(join(tmpdir(), "bench-lease-"));
  try {
    const report = await new LeaseGate(process.argv[1] ?? "", directory).run();
    console.log(JSON.stringify(report, null, 2));
    const out = process.env.EMBEDDED_LEASE_OUT;
    if (out !== undefined) writeFileSync(out, JSON.stringify(report, null, 2));
    if (report.failures.length > 0) {
      console.error(report.failures.join("\n"));
      process.exitCode = 1;
    }
  } finally {
    rmSync(directory, { recursive: true, force: true });
  }
}
