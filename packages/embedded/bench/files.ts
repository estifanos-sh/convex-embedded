import { fork } from "node:child_process";
import { createHash } from "node:crypto";
import { mkdir, writeFile } from "node:fs/promises";
import { dirname, join } from "node:path";

import { ConvexHttpClient } from "convex/browser";
import { makeFunctionReference } from "convex/server";
import type { GenericId } from "convex/values";

import { Footprint } from "./linear/footprint";
import * as files from "./linear/local/files";
import type { Row } from "./linear/measure";
import { Outage } from "./linear/outage";
import { Replica } from "./linear/replica";
import { NodeTransfer } from "../src/node/transfer";
import { WsDialer } from "../src/node/socket";
import type { Incoming, Outgoing, Transfer } from "../src/storage/transfer";
import type { FileSurface } from "../src/storage/types";
import type { Setting } from "./search";
import { Device } from "./device";
import { Verdict } from "./verdict";

const attach = makeFunctionReference<"mutation">("attachments:attach");
const list = makeFunctionReference<"query">("attachments:list");
const copies = makeFunctionReference<"query">("storage:copies");
const urls = makeFunctionReference<"query">("attachments:urls");
const seed = makeFunctionReference<"mutation">("notes:seed");
const type = makeFunctionReference<"mutation">("notes:type");
const text = makeFunctionReference<"query">("notes:text");

const DEVICES = 3;
/** The sizes of the files the first device stores offline; the online one is the bench's file size. */
const OFFLINE = [1, 3 * 4096 + 7, (1 << 20) + 13];
/** The row the online file's row is, past every offline row. */
const ONLINE = 100;
/** The typist's first marker; its keystroke k types `MARKS + k`. */
const MARKS = 0x4e00;
const MARKED = 0x9fff - MARKS;
/** How often the typist types while the uploading device stores and posts its file. */
const TYPE_MS = 20;
/**
 * The uploading device's uplink, in bytes a millisecond (10 MiB/s): a POST to a backend on this
 * machine ends between two of the typist's deliveries, where one over a real uplink spans many.
 */
const UPLINK = (10 * 1024 * 1024) / 1000;
const now = () => performance.timeOrigin + performance.now();

interface Listed {
  n: number;
  file: GenericId<"_storage"> | null;
  sha256: string | null;
  size: number | null;
}
type Order =
  | { go: "offline" }
  | { go: "hold"; note: string }
  | { go: "type"; note: string }
  | { go: "stop" }
  | { go: "flow" }
  | { go: "online"; bytes: number }
  | { go: "settle" }
  | { go: "read" }
  | { go: "close" };
type Report =
  | { done: "ready" }
  | { done: "holding" }
  | { done: "flowing" }
  | { done: "posted"; size: number; post: [number, number] }
  | { done: "typed"; born: [number, number][]; errors: string[] }
  | { done: "flow"; seen: [number, number][] }
  | { done: "stored"; files: { n: number; id: string }[]; errors: string[] }
  | { done: "settled"; idle: boolean; state: string; posts: number }
  | { done: "read"; rows: Listed[]; digests: (string | null)[]; errors: string[] }
  | { done: "closed" }
  | { done: "failed"; error: string };

/**
 * The `files` product check (AGENTS.md "Files"), on three devices, each a process of its own on
 * the addon, against the private backend `tool bench --venue backend` deployed the bench's
 * application to (`linear/convex/attachments.ts`).
 *
 * 1. `offline`: the first device, its network down, stores three files and names each in a row of
 *    its own, a row naming no file after each, then its network comes back.
 * 2. `online`: it stores a file of the bench's file size and, before that file's upload can have
 *    landed, names it in a row and writes a row naming none: the row naming the file waits for its
 *    upload, and the batch carrying the rows before it ends before it (the Order law). Meanwhile
 *    the second device types into a note the first watches, a keystroke every `TYPE_MS`, and the
 *    first must keep showing them while its file's POST is in flight: replication never waits on
 *    a transfer. The report's `flow` gives the POST's time, the longest stretch of it in which the
 *    first device showed no new keystroke (`gapMs`), and each keystroke's delivery to it. The
 *    moment that POST answers, before the device has the answer, its network goes down, so
 *    binding the file the POST stored fails, and it comes back once the device reported that
 *    failure: the retry binds the same file, so the device posts its bytes once and the
 *    deployment stores no second copy (the Durable law).
 *
 * Every write applies: the deployment holds every row, each naming a file whose bytes it holds
 * and whose digest is the one its device stored. Every device lists the deployment's rows with
 * each file's sha256 and size, and holds each file's bytes; the first device reads each file by
 * the id it minted; the deployment stores each file once. It passes when every device went idle and agrees with the deployment on every
 * row and every file's bytes. Every wait is bounded by `EMBEDDED_CHECKS_SETTLE_MS`, and the run by
 * `EMBEDDED_BENCH_GUARD_MS`. It writes `PREFIX.backend.SCALE.files.json` and exits 1 when red.
 */
export class FilesCheck {
  constructor(private readonly setting: Setting) {}

  /** One device's process: the first stores and names files on its orders; every one reads. */
  async device(index: number, run: string): Promise<void> {
    process.on("disconnect", () => process.exit(1));
    const { url, stores, settleMs } = this.setting;
    const network = new Outage(new WsDialer(), index === 0);
    const send = (report: Report) => process.send!(report);
    /** The online file's size, whose POST's answer cuts the network once. */
    let trip: number | undefined;
    let tripped = 0;
    const posts = new Posts(
      (size, post) => send({ done: "posted", size, post }),
      async (size) => {
        if (size !== trip) return;
        tripped += 1;
        if (tripped > 1) return;
        network.cut();
        await Promise.race([
          replica.replication((state) => state.status === "offline"),
          new Promise((resolve) => setTimeout(resolve, settleMs)),
        ]);
        void Promise.race([
          replica.replication((state) => state.status === "error"),
          new Promise((resolve) => setTimeout(resolve, settleMs)),
        ]).then(() => {
          network.down = false;
        });
      },
    );
    const replica = new Replica(
      join(stores, `files-${run}-d${index}`, "store.db"),
      url,
      network,
      posts,
    );
    const me = new Device(replica, settleMs);
    me.watch();
    await replica.open(true);
    const stops = [replica.watch<Listed[]>(list, { run }, () => {})];
    const seen = new Map<number, number>();
    let typing: Promise<void> | undefined;
    let typed = 0;
    const store = (bytes: number, n: number) =>
      replica.action(files.fileSalted, { bytes, salt: FilesCheck.#salt(run, n) });
    const attempt = async (errors: string[], call: () => Promise<unknown>) => {
      try {
        await call();
      } catch (error) {
        errors.push(String(error).slice(0, 200));
      }
    };
    process.on("message", (order: Order) => {
      void (async () => {
        if (order.go === "hold") {
          await new Promise<void>((held) => {
            stops.push(
              replica.watch<string | null>(text, { id: order.note }, (answer) => {
                if (answer === null) return;
                const at = now();
                for (const ch of answer) {
                  const mark = ch.codePointAt(0)! - MARKS;
                  if (mark < 0 || mark >= MARKED || seen.has(mark)) continue;
                  seen.set(mark, at);
                  if (seen.size === 1) send({ done: "flowing" });
                }
                held();
              }),
            );
          });
          send({ done: "holding" });
        } else if (order.go === "type") {
          const born: [number, number][] = [];
          const errors: string[] = [];
          const pending: Promise<void>[] = [];
          typed = 0;
          typing = (async () => {
            for (let due = now(); typed < MARKED; due += TYPE_MS) {
              await new Promise((resolve) => setTimeout(resolve, Math.max(0, due - now())));
              if (typing === undefined) break;
              const mark = typed;
              typed += 1;
              born.push([mark, now()]);
              pending.push(
                attempt(errors, () =>
                  replica.mutation(type, {
                    id: order.note,
                    text: String.fromCodePoint(MARKS + mark),
                  }),
                ),
              );
            }
            await Promise.all(pending);
            send({ done: "typed", born, errors });
          })();
        } else if (order.go === "stop") {
          const stopped = typing;
          typing = undefined;
          await stopped;
        } else if (order.go === "flow") {
          send({ done: "flow", seen: [...seen] });
        } else if (order.go === "offline") {
          const stored: { n: number; id: string }[] = [];
          const errors: string[] = [];
          for (const [at, bytes] of OFFLINE.entries()) {
            const n = 2 * at;
            await attempt(errors, async () => {
              const id = await store(bytes, n);
              stored.push({ n, id });
              await replica.mutation(attach, { run, n, file: id });
              await replica.mutation(attach, { run, n: n + 1 });
            });
          }
          network.down = false;
          send({ done: "stored", files: stored, errors });
        } else if (order.go === "online") {
          trip = order.bytes;
          const stored: { n: number; id: string }[] = [];
          const errors: string[] = [];
          await attempt(errors, async () => {
            const id = await store(order.bytes, ONLINE);
            stored.push({ n: ONLINE, id });
            await Promise.all([
              replica.mutation(attach, { run, n: ONLINE, file: id }),
              replica.mutation(attach, { run, n: ONLINE + 1 }),
            ]);
          });
          send({ done: "stored", files: stored, errors });
        } else if (order.go === "settle") {
          const idle = await Promise.race([
            replica.idle().then(() => true),
            new Promise<boolean>((resolve) => setTimeout(() => resolve(false), settleMs)),
          ]);
          send({
            done: "settled",
            idle,
            state: me.reason ?? JSON.stringify(replica.state()).slice(0, 600),
            posts: tripped,
          });
        } else if (order.go === "read") {
          const errors: string[] = [];
          let rows: Listed[] = [];
          const digests: (string | null)[] = [];
          await attempt(errors, async () => {
            rows = (await replica.query(list, { run })) as Listed[];
            for (const row of rows)
              digests.push(
                row.file === null ? null : await replica.action(files.fileDigest, { id: row.file }),
              );
          });
          send({ done: "read", rows, digests, errors });
        } else {
          for (const stop of stops) stop();
          await replica.destroy();
          send({ done: "closed" });
          process.exit(0);
        }
      })();
    });
    send({ done: "ready" });
  }

  /** Drives the devices through the check and reports its verdict. */
  async parent(script: string, fileBytes: number): Promise<void> {
    const { url, scale, out, settleMs, guardMs } = this.setting;
    let stage = "start";
    const verdict = new Verdict(out, scale, "files");
    const guard = setTimeout(
      () => verdict.fail(`the check stalled past its guard at ${stage}`),
      guardMs,
    );
    const run = crypto.randomUUID().slice(0, 8);
    const hosted = new ConvexHttpClient(url);
    const children = Array.from({ length: DEVICES }, (_, index) =>
      fork(script, [], {
        env: {
          ...process.env,
          EMBEDDED_CHECKS_DEVICE: String(index),
          EMBEDDED_CHECKS_RUN: run,
        },
      }),
    );
    const reap = () => {
      for (const child of children) if (child.exitCode === null) child.kill();
    };
    process.on("exit", reap);
    const reports = children.map(() => [] as Report[]);
    const waiting: (() => void)[] = [];
    for (const [index, child] of children.entries()) {
      child.on("exit", (code) => {
        if (code !== 0) verdict.fail(`device ${index} exited ${code} at ${stage}`);
      });
      child.on("message", (report: Report) => {
        if (report.done === "failed")
          verdict.fail(`device ${index} failed at ${stage}: ${report.error}`);
        reports[index]!.push(report);
        for (const wake of waiting.splice(0)) wake();
      });
    }
    /** The next report of kind `done` from each of `from`, taken from what it sent. */
    const all = async <K extends Report["done"]>(
      done: K,
      from: number[] = children.map((_, at) => at),
    ): Promise<Extract<Report, { done: K }>[]> => {
      for (;;) {
        const found = from.map((index) =>
          reports[index]!.findIndex((report) => report.done === done),
        );
        if (found.every((at) => at >= 0))
          return found.map((at, slot) => reports[from[slot]!]!.splice(at, 1)[0]) as Extract<
            Report,
            { done: K }
          >[];
        await new Promise<void>((wake) => waiting.push(wake));
      }
    };
    const ask = <K extends Report["done"]>(order: Order, done: K, to?: number[]) => {
      const answered = all(done, to);
      for (const at of to ?? children.map((_, at) => at)) children[at]!.send(order);
      return answered;
    };
    const expected = new Map<number, string>([
      ...OFFLINE.map((bytes, at) => [2 * at, FilesCheck.#digest(bytes, run, 2 * at)] as const),
      [ONLINE, FilesCheck.#digest(fileBytes, run, ONLINE)],
    ]);
    const rows = [...expected.keys()].flatMap((n) => [n, n + 1]).sort((a, b) => a - b);

    const [note] = (await hosted.mutation(seed, { run, count: 1 })) as string[];

    stage = "open";
    await all("ready");
    const started = performance.now();
    stage = "offline";
    const [offline] = await ask({ go: "offline" }, "stored", [0]);
    stage = "hold";
    await ask({ go: "hold", note: note! }, "holding", [0, 1]);
    stage = "type";
    const flowing = all("flowing", [0]);
    children[1]!.send({ go: "type", note: note! } satisfies Order);
    await flowing;
    stage = "online";
    const posted = (async () => {
      for (;;) {
        const [post] = await all("posted", [0]);
        if (post!.size === fileBytes) return post!.post;
      }
    })();
    const [online] = await ask({ go: "online", bytes: fileBytes }, "stored", [0]);
    stage = "post";
    const post = await Promise.race([
      posted,
      new Promise<undefined>((resolve) => setTimeout(() => resolve(undefined), settleMs)),
    ]);
    // The keystrokes typed late in the POST are shown on the turn after it: let them land.
    await new Promise((resolve) => setTimeout(resolve, 1000));
    stage = "stop";
    const [typed] = await ask({ go: "stop" }, "typed", [1]);
    const [shown] = await ask({ go: "flow" }, "flow", [0]);
    const flow = FilesCheck.#flow(post, typed!.born, shown!.seen);
    const minted = [...offline!.files, ...online!.files];
    stage = "settle";
    const settled = await ask({ go: "settle" }, "settled");

    stage = "agree";
    const failures = [
      ...[...offline!.errors, ...online!.errors].map((error) => `device 0's run failed: ${error}`),
      ...typed!.errors.map((error) => `device 1's typing failed: ${error}`),
      ...(post === undefined
        ? ["device 0 never posted its file"]
        : flow.typed === 0
          ? [`no keystroke was typed during device 0's ${flow.postMs} ms POST`]
          : flow.shown === 0
            ? [`device 0 showed no new keystroke while its ${flow.postMs} ms POST was in flight`]
            : []),
    ];
    if (settled[0]!.posts !== 1)
      failures.push(`device 0 posted its online file ${settled[0]!.posts} times`);
    const deadline = performance.now() + settleMs;
    let target: Listed[] = [];
    let stored: number[] = [];
    let bytes = new Map<number, string>();
    let read: Extract<Report, { done: "read" }>[] = [];
    const parted = () => [
      ...rows.flatMap((n) => {
        const row = target.find((held) => held.n === n);
        const file = expected.get(n);
        if (row === undefined) return [`the deployment holds no row ${n}`];
        if (file === undefined) return row.file === null ? [] : [`row ${n} names a file`];
        return [
          ...(row.sha256 === null ? [`the deployment holds no file of row ${n}`] : []),
          ...(row.sha256 !== null && FilesCheck.#hex(row.sha256) !== file
            ? [`the deployment's file of row ${n} has another sha256`]
            : []),
          ...(bytes.get(n) === file ? [] : [`the deployment's bytes of row ${n} are not its file`]),
        ];
      }),
      ...[...expected.keys()].flatMap((n, at) =>
        stored[at] === 1 ? [] : [`the deployment stores row ${n}'s file ${stored[at]} times`],
      ),
      ...read.flatMap((held, index) => [
        ...held.errors.map((error) => `device ${index} could not read: ${error}`),
        ...FilesCheck.#apart(held.rows, target).map(
          (part) => `device ${index}'s rows part from the deployment's: ${part}`,
        ),
        ...held.rows.flatMap((row, at) => {
          const file = expected.get(row.n);
          return file === undefined || held.digests[at] === file
            ? []
            : [`device ${index} does not hold the bytes of row ${row.n}'s file`];
        }),
        ...(index === 0
          ? minted.flatMap(({ n, id }) =>
              held.rows.find((row) => row.n === n)?.file === id
                ? []
                : [`device 0 does not read row ${n}'s file by the id it minted`],
            )
          : []),
      ]),
    ];
    let left: string[] = [];
    do {
      target = ((await hosted.query(list, { run })) as Listed[]).sort((a, b) => a.n - b.n);
      stored = (await hosted.query(copies, {
        sha256: [...expected.values()].map((hex) => Buffer.from(hex, "hex").toString("base64")),
      })) as number[];
      bytes = new Map();
      for (const { n, url } of (await hosted.query(urls, { run })) as {
        n: number;
        url: string | null;
      }[]) {
        if (url === null) continue;
        const body = await fetch(url);
        if (body.ok)
          bytes.set(
            n,
            createHash("sha256")
              .update(Buffer.from(await body.arrayBuffer()))
              .digest("hex"),
          );
      }
      read = await ask({ go: "read" }, "read");
      for (const held of read) held.rows.sort((a, b) => a.n - b.n);
      left = parted();
      if (left.length > 0) await new Promise((resolve) => setTimeout(resolve, 500));
    } while (left.length > 0 && performance.now() < deadline);
    const agreed = performance.now();
    failures.push(...left);
    for (const [index, held] of settled.entries())
      if (!held.idle) failures.push(`device ${index} never went idle: ${held.state}`);

    stage = "close";
    await ask({ go: "close" }, "closed");

    const row: Row = {
      browser: "node",
      scale,
      subject: "embedded",
      workload: "files",
      phase: "once",
      ops: rows.length,
      ms: agreed - started,
      io: undefined,
      memory: { process: Footprint.read() },
    };
    const report = {
      browser: "node",
      rows: [row],
      timed: [(performance.timeOrigin + started) / 1000, (performance.timeOrigin + agreed) / 1000],
      check: {
        pass: failures.length === 0,
        failures,
        root: "not exposed by the product",
        lost: rows.length - target.length,
        intended: { heads: 0, rejected: 0 },
        happened: { heads: 0, rejected: 0 },
        cascade: { count: 0, records: rows.length, fraction: 0 },
        devices: settled.map((held, device) => ({
          device,
          idle: held.idle,
          valuesMatch: !left.some((failure) => failure.startsWith(`device ${device}`)),
        })),
        files: { count: expected.size, bytes: [...OFFLINE, fileBytes], posts: settled[0]!.posts },
      },
      flow,
    };
    if (out !== undefined) {
      const path = `${out}.backend.${scale}.files.json`;
      await mkdir(dirname(path), { recursive: true });
      await writeFile(path, JSON.stringify(report, null, 2));
    }
    console.info(`check files: ${JSON.stringify(report.check)}`);
    console.info(`check files flow: ${JSON.stringify(flow)}`);
    clearTimeout(guard);
    process.exit(failures.length === 0 ? 0 : 1);
  }

  /**
   * How the typist's keystrokes reached the uploading device during its file's POST: how many
   * were typed in it, how many it showed while the POST was in flight, the longest stretch of the
   * POST in which it showed none new, and how long each typed in it took to show.
   */
  static #flow(
    this: void,
    post: [number, number] | undefined,
    born: readonly [number, number][],
    seen: readonly [number, number][],
  ) {
    if (post === undefined) return { postMs: 0, typed: 0, shown: 0, gapMs: 0, visible: undefined };
    const [from, to] = post;
    const shownAt = new Map(seen);
    const typed = born.filter(([, at]) => at >= from && at <= to);
    const during = seen.map(([, at]) => at).filter((at) => at > from && at < to);
    const arrivals = [from, ...during, to].sort((a, b) => a - b);
    let gapMs = 0;
    for (let at = 1; at < arrivals.length; at += 1)
      gapMs = Math.max(gapMs, arrivals[at]! - arrivals[at - 1]!);
    const visible = typed
      .flatMap(([mark, at]) => {
        const shownAtMark = shownAt.get(mark);
        return shownAtMark === undefined ? [] : [shownAtMark - at];
      })
      .sort((a, b) => a - b);
    const quantile = (q: number) =>
      visible.length === 0
        ? undefined
        : Math.round(visible[Math.min(visible.length - 1, Math.floor(q * visible.length))]!);
    return {
      postMs: Math.round(to - from),
      typed: typed.length,
      shown: during.length,
      gapMs: Math.round(gapMs),
      visible: { p50: quantile(0.5), p90: quantile(0.9), max: quantile(1) },
    };
  }

  /** The first row a device lists otherwise than the deployment, each by its file's content. */
  static #apart(this: void, rows: readonly Listed[], target: readonly Listed[]): string[] {
    const shown = (row: Listed | undefined) =>
      JSON.stringify(
        row === undefined
          ? null
          : { n: row.n, file: row.file !== null, sha256: row.sha256, size: row.size },
      );
    for (let at = 0; at < Math.max(rows.length, target.length); at += 1)
      if (shown(rows[at]) !== shown(target[at]))
        return [`${shown(rows[at])} against ${shown(target[at])}`];
    return [];
  }

  static #salt(this: void, run: string, n: number): string {
    return `${run}-${n}`;
  }

  /** The hex SHA-256 of the file `fileSalted` stores for row `n` of `run`. */
  static #digest(this: void, bytes: number, run: string, n: number): string {
    const page = `convex-embedded ${FilesCheck.#salt(run, n)} `.padEnd(4096, ".");
    return createHash("sha256")
      .update(page.repeat(Math.floor(bytes / page.length)) + page.slice(0, bytes % page.length))
      .digest("hex");
  }

  /** A `_storage` document's base64 digest as hex. */
  static #hex(this: void, base64: string): string {
    return Buffer.from(base64, "base64").toString("hex");
  }
}

/**
 * Node's transfer over an uplink of `UPLINK`, each chunk sent no sooner than the uplink carries
 * the ones before it, reporting each upload's size and when its POST began and answered, and
 * handing the device its answer only once `answered` has run.
 */
class Posts implements Transfer {
  private readonly inner = new NodeTransfer();

  constructor(
    private readonly posted: (size: number, post: [number, number]) => void,
    private readonly answered: (size: number) => Promise<void>,
  ) {}

  async upload(
    file: Pick<FileSurface, "chunk">,
    upload: Outgoing,
    signal: AbortSignal,
  ): Promise<{ status: number; body: string }> {
    const from = now();
    let sent = 0;
    const paced = {
      chunk: async (content: number, index: number) => {
        const piece = await file.chunk(content, index);
        sent += piece?.length ?? 0;
        await new Promise((resolve) => setTimeout(resolve, from + sent / UPLINK - now()));
        return piece;
      },
    };
    const answer = await this.inner.upload(paced, upload, signal);
    this.posted(upload.size, [from, now()]);
    await this.answered(upload.size);
    return answer;
  }

  download(file: Pick<FileSurface, "append">, download: Incoming, signal: AbortSignal) {
    return this.inner.download(file, download, signal);
  }
}
