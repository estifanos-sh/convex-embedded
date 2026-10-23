import { createHash, randomBytes } from "node:crypto";
import { mkdirSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";

import { ConvexHttpClient } from "convex/browser";
import { makeFunctionReference } from "convex/server";

import { EmbeddedInvariantError } from "../src/lib/error";
import { Footprint } from "./linear/footprint";
import type { Row } from "./linear/measure";
import { Replica } from "./linear/replica";
import type { Setting } from "./search";
import { Verdict } from "./verdict";

const store = makeFunctionReference<"mutation">("attachments:store");
const storeNested = makeFunctionReference<"mutation">("attachments:storeNested");
const storeThenThrow = makeFunctionReference<"mutation">("attachments:storeThenThrow");
const storeWalked = makeFunctionReference<"mutation">("attachments:storeWalked");
const read = makeFunctionReference<"mutation">("attachments:read");
const sign = makeFunctionReference<"mutation">("attachments:sign");
const list = makeFunctionReference<"query">("attachments:list");
const copies = makeFunctionReference<"query">("storage:copies");

/** Each file the check stores, by its row: its size, and whether the device is offline. */
const FILES = [
  { n: 0, size: 1000, offline: false },
  { n: 1, size: 3 * 4096 + 7, offline: true },
  { n: 2, size: (1 << 20) + 13, offline: true },
  { n: 3, size: 17, offline: true },
  { n: 4, size: 5000, offline: true },
] as const;
/** The row a mutation that throws after storing would have named. */
const THROWN = 9;

type Listed = { n: number; file: string | null; sha256: string | null; size: number | null };
type Read = { bytes: ArrayBuffer | null; type: string | null; filesRead: number };
type Walked = { stored: boolean; scheduled: boolean };

/**
 * The `stored` product check: docs/laws/files.md (Stored) for `ctx.storage.store` and
 * `ctx.storage.get` in a replicated mutation (convex 1.48). One device on the addon, its network
 * cut and raised, against the private backend `run.ts --venue backend` deployed the bench's
 * application to (`linear/convex/attachments.ts`).
 *
 * 1. `online`: the device, holding `attachments:list` of the run, stores file 0 in `attachments:store`.
 * 2. `offline`: it stores file 1 and file 2 the same way, files 3 and 4 in `storeNested` (one
 *    stored by the mutation, one by its nested call of `store`), and runs `storeThenThrow`, which
 *    throws after storing, then its network comes back.
 * 3. `read`: the device reads each file back by the id its run minted and by the hosted id the
 *    deployment's row names, in `attachments:read`, and the deployment reads it by its id in the
 *    same mutation, run by no device.
 * 4. `sign`: the device's run of `attachments:sign` is refused `EMBEDDED_UNSUPPORTED`; the
 *    deployment's own run is reported as it answers.
 * 5. `walked`: `attachments:storeWalked`, run by the device online and offline and by the
 *    deployment, stores a file and schedules a job, then walks `_storage` and
 *    `_scheduled_functions` newest first in the same run.
 *
 * It passes when the deployment and the device hold the same five rows, each naming a file of the
 * bytes its device stored, the deployment storing each digest once (the replay answered the
 * device's upload rather than storing a second copy) and none for the throwing mutation; every read
 * answers the stored bytes and counts one file read; the device refuses `signJwt`; and every walk
 * of step 5 lists the file and the job its own run wrote, on the device as on the deployment. Waits are
 * bounded by `EMBEDDED_CHECKS_SETTLE_MS` as a hang guard; it writes
 * `PREFIX.backend.SCALE.stored.json` and exits 1 when red.
 */
export class StoredCheck {
  constructor(private readonly setting: Setting) {}

  async run(): Promise<void> {
    const { url, scale, out, stores, settleMs, guardMs } = this.setting;
    const verdict = new Verdict(out, scale, "stored");
    let stage = "open";
    const guard = setTimeout(
      () => verdict.fail(`the stored check stalled past its guard at ${stage}`),
      guardMs,
    );
    const failures: string[] = [];
    const started = performance.now();
    const run = crypto.randomUUID().slice(0, 8);
    const hosted = new ConvexHttpClient(url);
    const posted: number[] = [];
    const device = new Replica(join(stores, `stored-${run}`, "store.db"), url, {
      posts: { posted: (size) => posted.push(size), answered: async () => {} },
    });
    await device.open(true);

    const bounded = async (what: string, waited: Promise<void>) => {
      let timer: ReturnType<typeof setTimeout> | undefined;
      const late = new Promise<false>((resolve) => {
        timer = setTimeout(() => resolve(false), settleMs);
      });
      const landed = await Promise.race([waited.then(() => true as const), late]);
      clearTimeout(timer);
      if (!landed) failures.push(`${stage}: ${what} within ${settleMs} ms (${device.fault ?? ""})`);
    };
    const failed = async (call: () => Promise<unknown>): Promise<string | undefined> => {
      try {
        await call();
        return undefined;
      } catch (error) {
        return error instanceof Error && "code" in error ? String(error.code) : String(error);
      }
    };
    const bytes = new Map<number, Uint8Array>(
      [...FILES.map(({ n, size }) => [n, size] as const), [THROWN, 777] as const].map(
        ([n, size]) => [n, new Uint8Array(randomBytes(size))],
      ),
    );
    const held = (n: number): Uint8Array => {
      const file = bytes.get(n);
      if (file === undefined) throw new EmbeddedInvariantError(`the check stores no file ${n}`);
      return file;
    };
    const of = (n: number): ArrayBuffer => held(n).slice().buffer;
    const digest = (n: number) => createHash("sha256").update(held(n)).digest("base64");
    const same = (answer: ArrayBuffer | null, n: number) =>
      answer !== null && Buffer.from(answer).equals(Buffer.from(held(n)));
    // A file no held page's row names leaves the device once uploaded (files.md, Hosted).
    const unwatch = device.watch<Listed[]>(list, { run }, () => {});
    await bounded("the device to come online", device.idle());

    stage = "online";
    const minted = new Map<number, string>();
    minted.set(0, String(await device.mutation(store, { run, n: 0, bytes: of(0), type: "a/b" })));
    await bounded("file 0 to settle", device.idle());

    stage = "offline";
    device.network.cut();
    for (const n of [1, 2])
      minted.set(n, String(await device.mutation(store, { run, n, bytes: of(n), type: "" })));
    await device.mutation(storeNested, { run, n: 3, first: of(3), second: of(4) });
    const thrown = await failed(() =>
      device.mutation(storeThenThrow, { run, n: THROWN, bytes: of(THROWN) }),
    );
    if (thrown === undefined) failures.push("offline: storeThenThrow did not throw");
    device.network.raise();
    await bounded("the offline files to settle", device.idle());

    stage = "landed";
    const there = (await hosted.query(list, { run })) as Listed[];
    const here = (await device.query(list, { run })) as Listed[];
    const ns = FILES.map(({ n }) => n);
    if (JSON.stringify(there.map(({ n }) => n)) !== JSON.stringify(ns))
      failures.push(`landed: the deployment holds rows ${JSON.stringify(there)}`);
    if (JSON.stringify(here) !== JSON.stringify(there))
      failures.push(`landed: the device holds ${JSON.stringify(here)}`);
    for (const row of there)
      if (row.sha256 !== digest(row.n) || row.size !== held(row.n).length)
        failures.push(`landed: row ${row.n} names a file of other bytes ${JSON.stringify(row)}`);
    const counted = (await hosted.query(copies, {
      sha256: [...ns, THROWN].map(digest),
    })) as number[];
    if (counted.slice(0, ns.length).some((count) => count !== 1))
      failures.push(`landed: the deployment stores copies ${JSON.stringify(counted)}`);
    if (counted[ns.length] !== 0)
      failures.push(`landed: the throwing mutation's file is stored ${counted[ns.length]} times`);

    stage = "read";
    const reads: { n: number; by: string; filesRead: number; same: boolean }[] = [];
    const check = (n: number, by: string, answer: Read) => {
      reads.push({ n, by, filesRead: answer.filesRead, same: same(answer.bytes, n) });
      if (!same(answer.bytes, n) || answer.filesRead !== 1)
        failures.push(
          `read: file ${n} by ${by} read ${answer.bytes?.byteLength ?? null} bytes, ${answer.filesRead} files`,
        );
    };
    for (const row of there) {
      if (row.file === null) continue;
      check(row.n, "hosted id", (await device.mutation(read, { file: row.file })) as Read);
      check(row.n, "deployment", (await hosted.mutation(read, { file: row.file })) as Read);
      const local = minted.get(row.n);
      if (local !== undefined)
        check(row.n, "minted id", (await device.mutation(read, { file: local })) as Read);
    }

    stage = "sign";
    const refused = await failed(() => device.mutation(sign, { subject: run }));
    if (refused !== "EMBEDDED_UNSUPPORTED")
      failures.push(`sign: the device's run answered ${refused ?? "a token"}`);
    let signed: string;
    try {
      const token = String(await hosted.mutation(sign, { subject: run }));
      signed = `${token.split(".").length} parts, ${token.length} chars`;
    } catch (error) {
      signed = String(error).slice(0, 200);
    }

    stage = "walked";
    const walkedBytes = () => new Uint8Array(randomBytes(64)).buffer;
    const walks: Record<string, Walked> = {};
    walks.device = (await device.mutation(storeWalked, { run, bytes: walkedBytes() })) as Walked;
    device.network.cut();
    walks.offline = (await device.mutation(storeWalked, { run, bytes: walkedBytes() })) as Walked;
    device.network.raise();
    walks.deployment = (await hosted.mutation(storeWalked, {
      run,
      bytes: walkedBytes(),
    })) as Walked;
    await bounded("the walked runs to settle", device.idle());
    for (const [by, walk] of Object.entries(walks))
      if (!walk.stored || !walk.scheduled)
        failures.push(`walked: the ${by} run's walks list its own ${JSON.stringify(walk)}`);

    unwatch();
    await device.destroy();
    clearTimeout(guard);
    for (const failure of failures) console.error(`stored: ${failure}`);
    const storedBytes = FILES.reduce((sum, { size }) => sum + size, 0);
    const postedBytes = posted.reduce((sum, size) => sum + size, 0);
    const row: Row = {
      browser: "node",
      scale,
      subject: "embedded",
      workload: "stored",
      phase: "once",
      ops: FILES.length,
      ms: performance.now() - started,
      io: undefined,
      memory: { process: Footprint.read() },
    };
    const report = {
      browser: "node",
      rows: [row],
      scale,
      files: FILES.length,
      storedBytes,
      posts: posted.length,
      postedBytes,
      copies: counted,
      thrown,
      reads,
      deviceSign: refused,
      deploymentSign: signed,
      walks,
      check: { pass: failures.length === 0, failures },
    };
    console.log(JSON.stringify({ ...report, rows: undefined }));
    if (out !== undefined) {
      const path = `${out}.backend.${scale}.stored.json`;
      mkdirSync(dirname(path), { recursive: true });
      writeFileSync(path, JSON.stringify(report, null, 2));
    }
    process.exit(failures.length === 0 ? 0 : 1);
  }
}
