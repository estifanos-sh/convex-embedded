import { createHash, randomBytes } from "node:crypto";
import { mkdirSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";

import { ConvexHttpClient } from "convex/browser";
import { makeFunctionReference } from "convex/server";
import type { GenericId } from "convex/values";

import { EmbeddedInvariantError } from "../src/lib/error";
import { Minted } from "../src/lib/minted";
import { record, text } from "../src/lib/record";
import { Walk } from "../src/schema/id";
import schema from "./linear/convex/schema";
import * as files from "./linear/local/files";
import * as jobs from "./linear/local/jobs";
import { Replica } from "./linear/replica";
import type { Venue } from "./search";
import { Verdict, type Row } from "./verdict";
import type { Release, Unreturned } from "../../../docs/spec/sync/pages.yaml";
import type { States } from "../../../docs/spec/sync/status.yaml";
import type { Uninstalled } from "../../../docs/spec/files/reads.yaml";
import type { Stored as StoredRule } from "../../../docs/spec/files/storage.yaml";
import type { Bind, One } from "../../../docs/spec/files/upload.yaml";
import type { Downloads, Absent, Refused } from "../../../docs/spec/files/hosted.yaml";
import type { Holds } from "../../../docs/spec/queries/watches.yaml";
import type { Resolved } from "../../../docs/spec/sync/hosted.yaml";
import type { First } from "../../../docs/spec/storage/ids.md";

/**
 * Local commits, each a pull, that a device whose downloads keep failing makes once it settles:
 * past one walk of its files, which the reconnect clock may start meanwhile, none reads them again.
 */
const PULLS = 40;

const store = makeFunctionReference<"mutation">("attachments:store");
const storeNested = makeFunctionReference<"mutation">("attachments:storeNested");
const storeThenThrow = makeFunctionReference<"mutation">("attachments:storeThenThrow");
const storeWalked = makeFunctionReference<"mutation">("attachments:storeWalked");
const read = makeFunctionReference<"mutation">("attachments:read");
const sign = makeFunctionReference<"mutation">("attachments:sign");
const list = makeFunctionReference<"query">("attachments:list");
const urls = makeFunctionReference<"query">("attachments:urls");
const copies = makeFunctionReference<"query">("storage:copies");
const nest = makeFunctionReference<"mutation">("folders:nest");
const nestLoose = makeFunctionReference<"mutation">("folders:nestLoose");
const folders = makeFunctionReference<"query">("folders:list");
const normalized = makeFunctionReference<"mutation">("folders:normalized");
const seed = makeFunctionReference<"mutation">("watch:seed");
const bump = makeFunctionReference<"mutation">("watch:bump");
const paper = makeFunctionReference<"mutation">("papers:create");
const paragraphs = makeFunctionReference<"mutation">("papers:seed");
const split = makeFunctionReference<"mutation">("papers:split");
const outline = makeFunctionReference<"query">("papers:outline");
const titled = makeFunctionReference<"query">("papers:get");
const paged = makeFunctionReference<"query">("papers:page");
const order = makeFunctionReference<"mutation">("papers:order");

/** The splits the `held page` stage makes after the one refused and the one left unwritten. */
const AFTER = 20;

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
/**
 * The files the `nested` stage stores offline, each by the row of `folders` that names it and
 * where: row 0 from arguments typed as the table is, row 1 from arguments typed `v.any()`.
 */
const NESTED = [
  { n: 0, at: "values/photo", size: 2048 },
  { n: 0, at: "pages/0", size: 3 * 4096 + 1 },
  { n: 0, at: "pages/1", size: 64 },
  { n: 0, at: "cover", size: 777 },
  { n: 1, at: "values/scan", size: 4096 },
  { n: 1, at: "pages/0", size: 333 },
] as const;
/** The row of `folders` the `nested` stage's first `normalized` run writes; the second writes the next. */
const NORMALIZED = 2;
/** The entries of each of a folder's `values` and `pages` whose walk is counted, then ten times as many. */
const WALKED = 8;

type Asked = { table: "_storage" | "folders" | "attachments"; id: string };
/** What `folders:normalized` answers: each id's `normalizeId`, then that of the row it inserted. */
type Normalized = (string | null)[];
type Caught = { n: number; sha256: string | null; caught?: string };
type Listed = { n: number; file: string | null; sha256: string | null; size: number | null };
type Url = { n: number; url: string | null };
type Paged = { page: { _id: string }[] };
type Read = { bytes: ArrayBuffer | null; type: string | null; filesRead: number };
type Walked = { stored: boolean; scheduled: boolean };
type Folder = {
  n: number;
  held: {
    at: string;
    value: string;
    file: GenericId<"_storage"> | null;
    sha256: string | null;
    size: number | null;
  }[];
};

/**
 * The `stored` product check: {@link StoredRule} for `ctx.storage.store` and
 * `ctx.storage.get` in a replicated mutation (convex 1.48). One device on the addon, its network
 * cut and raised, against the private backend `run.ts --race product` deployed the bench's
 * application to (`linear/convex/attachments.ts`).
 *
 * 1. `online`: the device, holding `attachments:list` of the run, stores file 0 in `attachments:store`.
 * 2. `offline`: it stores file 1 and file 2 the same way, files 3 and 4 in `storeNested` (one
 *    stored by the mutation, one by its nested call of `store`), and runs `storeThenThrow`, which
 *    throws after storing, then its network comes back.
 * 3. `read`: the device reads each file back by the id its run minted and by the hosted id the
 *    deployment's row names, in `attachments:read`, and the deployment reads it by its id in the
 *    same mutation, run by no device.
 * 4. `sign`: the device's run of `attachments:sign` is the deployment's to answer (a token online,
 *    and offline once it is reached, `mutations/replay.yaml`, Deployment); the deployment's own run is
 *    reported as it answers. A device-only action's `createFunctionHandle`
 *    and `log.audit` (`linear/local/files.ts`, `fileSyscall`), and a device-only mutation's
 *    `signJwt` (`fileSigned`), are refused `EMBEDDED_UNSUPPORTED`.
 * 5. `walked`: `attachments:storeWalked`, run by the device online and offline and by the
 *    deployment, stores a file and schedules a job, then walks `_storage` and
 *    `_scheduled_functions` newest first in the same run.
 *
 * It passes when the deployment and the device hold the same five rows, each naming a file of the
 * bytes its device stored, the deployment storing each digest once (the replay answered the
 * device's upload rather than storing a second copy) and none for the throwing mutation; every read
 * answers the stored bytes and counts one file read; the device's `signJwt` is answered by the deployment, online and once reached; and every walk
 * of step 5 lists the file and the job its own run wrote, on the device as on the deployment; in
 * step 6 the deployment's rows name each file by its hosted id, of the bytes stored, once each,
 * and keep both strings as written, the device's rows are the deployment's, the second device
 * holds every file's bytes, and the first, offline, still reads each file its held rows name, by
 * its minted id and its hosted id. In step 7 a third device whose every download fails holds the
 * rows naming the five files ({@link Uninstalled}): online its watch of `attachments:urls` answers no
 * `null`, offline the query is refused `EMBEDDED_UNHELD`, and once its downloads read and
 * its network returns the watch answers every URL, and a device-only query reading each file's
 * `_storage` document and catching its refusal never answers a stand-in online ({@link Uninstalled}).
 * In step 8 a device whose uploads are garbled in flight stores a file: its binding is rejected,
 * the record settles `rejected` `EMBEDDED_REJECTED` after one POST, and neither side keeps the row
 * ({@link Bind}). In steps 9 and 10 a device whose downloads answer 404 ({@link Absent}), and one
 * whose downloads answer other bytes ({@link Refused}), each answer no watch online and are refused
 * `EMBEDDED_UNHELD` offline, `PULLS` local commits read none of their files again past one
 * walk ({@link Downloads}), and once the network returns and its downloads read, answer every URL.
 * In a step between, a device whose watch of `attachments:urls` answered a run's one URL meets a
 * second file of that run whose download answers 404: each of `PULLS` local commits after it
 * resolves, the watch answering no `null` ({@link Holds}). In the next, a device holding a paper,
 * as a screen showing its title does ({@link Unreturned}), and its page and outline makes a split
 * the deployment's replay refuses, one it leaves unwritten, and
 * `AFTER` more, each once the outline drops the last one's block or, where the deployment wrote
 * it, names it by the id this device minted ({@link First}) or the deployment's, so it lands while
 * the watches hold
 * their answers: each resolves, and both answer the deployment's blocks ({@link Holds}). A split
 * the deployment runs for the device (a run that threw there, or one naming a row it does not
 * hold) answers the deployment's own id: that block never refiles, and the next split waits for the
 * outline to name it, its fold following the call's answer ({@link Resolved}).
 * In step 11 a device whose every transfer is refused at connect, uploads and downloads alike, as an
 * Android emulator's loopback refuses a backend's URL naming its host, holds a row naming a file the
 * deployment stored and places its own file by a device-only action calling `attachments:attach`
 * (`linear/local/files.ts`, `fileAttached`), as the notes demo places an image: while its upload is
 * refused and tried again its watch of the URLs answers no error and no `null` and replication reads
 * `online`, since a refused transfer is a wait, not the deployment out of reach ({@link One},
 * {@link Uninstalled}); reopened while its transfers are still refused, it answers the same before its
 * socket opens, the refused transfer counting no failed attempt ({@link States}); once the
 * transfers read, both URLs answer and the deployment holds both rows.
 * In step 12 a device whose first binding the deployment refuses `EMBEDDED_INVALID_ARGUMENT` posts
 * the file again after a new reservation, and the turn holds no diagnostic: the
 * refusal is a notice the driver heals itself ({@link Bind}, {@link One}). The report counts the property reads of the schema walk
 * (`schema/id.ts`) over a folder of `WALKED` and of ten times `WALKED` entries, and over a row of
 * a table typing no id. Waits are
 * bounded by `EMBEDDED_CHECKS_SETTLE_MS` as a hang guard; it writes
 * `PREFIX.backend.SCALE.stored.json` and exits 1 when red.
 */
export class StoredCheck {
  constructor(private readonly setting: Venue) {}

  async run(): Promise<void> {
    const { url, scale, out, stores, settleMs, guardMs } = this.setting;
    const verdict = new Verdict(out, scale, "stored");
    let stage = "open";
    const guard = setTimeout(
      () => verdict.fail(`the stored check stalled past its guard at ${stage}`),
      guardMs,
    );
    const failures: string[] = [];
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
    /** Holds the run's rows on the device ({@link Release}). */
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
    const throwing = failed(() =>
      device.mutation(storeThenThrow, { run, n: THROWN, bytes: of(THROWN) }),
    );
    device.network.raise();
    const thrown = await throwing;
    if (thrown === undefined) failures.push("offline: storeThenThrow did not throw");
    await bounded("the offline files to settle", device.idle());

    stage = "landed";
    const there = (await hosted.query(list, { run })) as Listed[];
    const here = (await device.query(list, { run })) as Listed[];
    const ns = FILES.map(({ n }) => n);
    if (JSON.stringify(there.map(({ n }) => n)) !== JSON.stringify(ns))
      failures.push(`landed: the deployment holds rows ${JSON.stringify(there)}`);
    if (!StoredCheck.#same(here, there, "attachments"))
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
    const online = await failed(async () => {
      const token = String(await device.mutation(sign, { subject: run }));
      if (token.split(".").length !== 3)
        failures.push(`sign: the device's online run answered ${token.slice(0, 40)}`);
    });
    if (online !== undefined) failures.push(`sign: the device's online run answered ${online}`);
    device.network.cut();
    const waited = failed(async () => {
      const token = String(await device.mutation(sign, { subject: run }));
      if (token.split(".").length !== 3)
        failures.push(`sign: the device's offline run answered ${token.slice(0, 40)}`);
    });
    device.network.raise();
    const refused = await waited;
    if (refused !== undefined) failures.push(`sign: the device's offline run answered ${refused}`);
    await bounded("the network to return", device.idle());
    const syscalls: Record<string, string | undefined> = {};
    for (const syscall of ["handle", "audit"] as const) {
      syscalls[syscall] = await failed(() => device.action(files.fileSyscall, { syscall }));
      if (syscalls[syscall] !== "EMBEDDED_UNSUPPORTED")
        failures.push(
          `sign: the device's ${syscall} syscall answered ${syscalls[syscall] ?? "a value"}`,
        );
    }
    const unsigned = await failed(() => device.mutation(files.fileSigned, {}));
    if (unsigned !== "EMBEDDED_UNSUPPORTED")
      failures.push(`sign: the device-only mutation's signJwt answered ${unsigned ?? "a token"}`);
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

    stage = "nested";
    const salt = (index: number) => `${run}-nested-${index}`;
    const unwatchFolders = device.watch<Folder[]>(folders, { run }, () => {});
    device.network.cut();
    const ids: GenericId<"_storage">[] = [];
    for (const [index, { size }] of NESTED.entries())
      ids.push(await device.action(files.fileSalted, { bytes: size, salt: salt(index) }));
    const unnamed = await device.action(files.fileSalted, {
      bytes: 500,
      salt: salt(NESTED.length),
    });
    const stranger = Minted.text("_storage", new Uint8Array(randomBytes(16)));
    const nestedErrors = [
      await failed(() =>
        device.mutation(nest, {
          run,
          n: 0,
          values: { photo: ids[0], label: "plain", stranger },
          pages: [
            { file: ids[1], caption: "one" },
            { file: ids[2], caption: "two" },
          ],
          cover: { file: ids[3] },
        }),
      ),
      await failed(() =>
        device.mutation(nestLoose, {
          run,
          n: 1,
          folder: { values: { scan: ids[4] }, pages: [{ file: ids[5], caption: "loose" }] },
        }),
      ),
    ];
    for (const error of nestedErrors)
      if (error !== undefined) failures.push(`nested: the device's run failed ${error}`);
    const strangerRow = Minted.text("folders", new Uint8Array(randomBytes(16)));
    const pendingAsked: Asked[] = [
      { table: "_storage", id: stranger },
      { table: "_storage", id: ids[0] },
      { table: "folders", id: strangerRow },
    ];
    const pending = (await device.mutation(normalized, {
      run,
      n: NORMALIZED,
      ids: pendingAsked,
    })) as Normalized;
    device.network.raise();
    await bounded("the nested files to settle", device.idle());
    const nestedThere = (await hosted.query(folders, { run })) as Folder[];
    const named = (n: number, at: string) =>
      nestedThere.find((row) => row.n === n)?.held.find((held) => held.at === at);
    const nestedHosted: (GenericId<"_storage"> | null | undefined)[] = [];
    for (const [index, { n, at, size }] of NESTED.entries()) {
      const held = named(n, at);
      nestedHosted.push(held?.file);
      if (
        held === undefined ||
        held.value.startsWith("_storage|") ||
        held.sha256 !== StoredCheck.#salted(size, salt(index)).toString("base64") ||
        held.size !== size
      )
        failures.push(`nested: row ${n} at ${at} names ${JSON.stringify(held ?? null)}`);
    }
    if (named(0, "values/label")?.value !== "plain")
      failures.push(`nested: the plain string reads ${JSON.stringify(named(0, "values/label"))}`);
    const strange = named(0, "values/stranger");
    if (strange?.value !== stranger || strange.sha256 !== null)
      failures.push(`nested: the stranger string reads ${JSON.stringify(strange ?? null)}`);
    const nestedCopies = (await hosted.query(copies, {
      sha256: NESTED.map(({ size }, index) =>
        StoredCheck.#salted(size, salt(index)).toString("base64"),
      ),
    })) as number[];
    if (nestedCopies.some((count) => count !== 1))
      failures.push(`nested: the deployment stores copies ${JSON.stringify(nestedCopies)}`);
    const values = (rows: Folder[]) => rows.filter(({ n }) => n < NORMALIZED);
    const nestedHere = (await device.query(folders, { run })) as Folder[];
    if (!StoredCheck.#same(values(nestedHere), values(nestedThere), "folders"))
      failures.push(`nested: the device holds ${JSON.stringify(nestedHere)}`);

    // Each answer the device's run gave, offline and then online, against the deployment's replay
    // of the same push: an id the device minted while its file or row is filed under it answers
    // that minted id there and the hosted id here, a minted spelling of a table row it never
    // minted answers its hosted spelling there and, once the table's number is learned, here (storage/ids.md,
    // Normalize; the first normalize runs before any folders row has been carried), and every
    // other answer is the same string.
    const answered = (n: number) =>
      (nestedThere.find((row) => row.n === n)?.held ?? []).map(({ value }) =>
        value === "null" ? null : value,
      );
    const pendingThere = answered(NORMALIZED);
    const pendingWanted = [
      null,
      nestedHosted[0] ?? "",
      pendingThere[2] ?? null,
      pendingThere[3] ?? "",
    ];
    if (
      JSON.stringify(pendingThere) !== JSON.stringify(pendingWanted) ||
      JSON.stringify(pending) !== JSON.stringify([null, ids[0], strangerRow, pending[3]]) ||
      pending[3] === null ||
      !pending[3].startsWith("folders|") ||
      pendingThere[2] === null ||
      pendingThere[3] === null
    )
      failures.push(
        `normalize: offline the device answers ${JSON.stringify(pending)}, the deployment ${JSON.stringify(pendingThere)}`,
      );
    const hostedRow = pendingThere[3] ?? strangerRow;
    const hostedFile = nestedHosted[0] ?? stranger;
    const settledAsked: Asked[] = [
      { table: "_storage", id: stranger },
      { table: "_storage", id: ids[0] },
      { table: "_storage", id: hostedFile },
      { table: "_storage", id: hostedRow },
      { table: "folders", id: strangerRow },
      { table: "folders", id: pending[3] ?? strangerRow },
      { table: "folders", id: hostedRow },
      { table: "folders", id: hostedFile },
      { table: "attachments", id: hostedRow },
    ];
    const settled = (await device.mutation(normalized, {
      run,
      n: NORMALIZED + 1,
      ids: settledAsked,
    })) as Normalized;
    await bounded("the normalized run to settle", device.idle());
    const settledThere = ((await hosted.query(folders, { run })) as Folder[])
      .find((row) => row.n === NORMALIZED + 1)
      ?.held.map(({ value }) => (value === "null" ? null : value));
    // The device names the row it minted by that id, whichever spelling asks ({@link First}).
    const settledWanted = (stranded: string | null, row: string | null) => [
      null,
      hostedFile,
      hostedFile,
      null,
      stranded,
      row,
      row,
      null,
      null,
    ];
    if (
      JSON.stringify(settled.slice(0, -1)) !==
        JSON.stringify(settledWanted(pendingThere[2] ?? null, pending[3] ?? null)) ||
      JSON.stringify(settledThere?.slice(0, -1)) !==
        JSON.stringify(settledWanted(pendingThere[2] ?? null, hostedRow))
    )
      failures.push(
        `normalize: online the device answers ${JSON.stringify(settled)}, the deployment ${JSON.stringify(settledThere ?? null)}`,
      );

    const digests = async (
      on: Replica,
      by: readonly (GenericId<"_storage"> | null | undefined)[],
    ) =>
      await Promise.all(
        by.map(async (id) =>
          id === null || id === undefined ? null : await on.action(files.fileDigest, { id }),
        ),
      );
    const wanted = NESTED.map(({ size }, index) =>
      StoredCheck.#salted(size, salt(index)).toString("hex"),
    );
    const matches = (held: (string | null)[]) => held.every((digest, at) => digest === wanted[at]);
    const second = new Replica(join(stores, `stored-${run}-second`, "store.db"), url);
    await second.open(true);
    const unwatchSecond = second.watch<Folder[]>(folders, { run }, () => {});
    await bounded("the second device to settle", second.idle());
    let received = await digests(second, nestedHosted);
    const deadline = performance.now() + settleMs;
    while (!matches(received) && performance.now() < deadline) {
      await new Promise((resolve) => setTimeout(resolve, 250));
      received = await digests(second, nestedHosted);
    }
    second.network.cut();
    const receivedOffline = await digests(second, nestedHosted);
    if (!matches(receivedOffline))
      failures.push(`nested: the second device holds ${JSON.stringify(receivedOffline)}`);
    unwatchSecond();
    await second.destroy();

    device.network.cut();
    const keptMinted = await digests(device, ids);
    const keptHosted = await digests(device, nestedHosted);
    const unnamedHeld = await digests(device, [unnamed]);
    device.network.raise();
    if (!matches(keptMinted))
      failures.push(`nested: the device reads by minted id ${JSON.stringify(keptMinted)}`);
    if (!matches(keptHosted))
      failures.push(`nested: the device reads by hosted id ${JSON.stringify(keptHosted)}`);
    if (unnamedHeld[0] !== StoredCheck.#salted(500, salt(NESTED.length)).toString("hex"))
      failures.push(`nested: the device reads its unnamed file as ${unnamedHeld[0]}`);
    unwatchFolders();

    stage = "pending";
    const withFiles = there.filter(({ file }) => file !== null).length;
    const withheld = new Set<string>();
    let everyWithheld: () => void = () => {};
    const withholding = new Promise<void>((resolve) => {
      everyWithheld = resolve;
    });
    const third = new Replica(join(stores, `stored-${run}-pending`, "store.db"), url, {
      withheld: (asked) => {
        withheld.add(asked);
        if (withheld.size >= withFiles) everyWithheld();
      },
    });
    await third.open(true);
    const shown: Url[][] = [];
    const caught: Caught[][] = [];
    const unwatchUrls = third.watch<Url[]>(urls, { run }, (answer) => shown.push(answer));
    const unwatchCaught = third.watch<Caught[]>(files.caughtFiles, { run }, (answer) =>
      caught.push(answer),
    );
    await bounded("every file's download to be withheld", withholding);
    const shownOnline = shown.length;
    if (shown.some((answer) => answer.some(({ url }) => url === null)))
      failures.push(`pending: online the watch answered ${JSON.stringify(shown)}`);
    const caughtOnline = caught.filter((answer) => answer.some(({ sha256 }) => sha256 === null));
    if (caughtOnline.length > 0)
      failures.push(
        `pending: online the device-only query answered a stand-in ${JSON.stringify(caughtOnline[0])}`,
      );
    third.network.cut();
    const pendingOffline = await failed(() => third.query(urls, { run }));
    if (pendingOffline !== "EMBEDDED_UNHELD")
      failures.push(
        `pending: offline getUrl of a file whose bytes are withheld answered ${pendingOffline ?? "a value"}`,
      );
    await third.withhold("read");
    third.network.raise();
    await bounded(
      "every withheld file's URL",
      third
        .until<Url[]>(
          urls,
          { run },
          (answer) => answer.length === withFiles && answer.every(({ url }) => url !== null),
        )
        .then(() => {}),
    );
    unwatchUrls();
    unwatchCaught();
    await third.destroy();
    const pendingFiles = {
      files: withFiles,
      withheld: withheld.size,
      shownOnline,
      caughtOnline: caughtOnline.length,
      offline: pendingOffline ?? null,
    };

    stage = "garbled upload";
    const sent: boolean[] = [];
    const garbling = new Replica(join(stores, `stored-${run}-garbling`, "store.db"), url, {
      sent: (garbled) => sent.push(garbled),
    });
    await garbling.open(true);
    await garbling.withhold("read", true);
    const garbledRun = `${run}-garbled`;
    const unwatchGarbled = garbling.watch<Listed[]>(list, { run: garbledRun }, () => {});
    await bounded("the garbling device to come online", garbling.idle());
    await garbling.mutation(store, { run: garbledRun, n: 0, bytes: of(0), type: "" });
    await bounded("the garbled upload's record to settle", garbling.idle());
    const garbledSettled = garbling.settled.findLast(
      (held) => held.function === "attachments:store",
    );
    const garbledThere = (await hosted.query(list, { run: garbledRun })) as Listed[];
    const garbledHere = (await garbling.query(list, { run: garbledRun })) as Listed[];
    unwatchGarbled();
    await garbling.destroy();
    const garbledUpload = {
      outcome: garbledSettled?.outcome ?? null,
      code: garbledSettled?.code ?? null,
      posts: sent.length,
      rowsThere: garbledThere.length,
      rowsHere: garbledHere.length,
    };
    if (
      garbledUpload.outcome !== "rejected" ||
      garbledUpload.code !== "EMBEDDED_REJECTED" ||
      garbledUpload.posts !== 1 ||
      garbledUpload.rowsThere !== 0 ||
      garbledUpload.rowsHere !== 0
    )
      failures.push(`garbled upload: ${JSON.stringify(garbledUpload)}`);

    const refusedDownloads: Record<string, unknown> = {};
    for (const withholding of ["missing", "garbled"] as const) {
      stage = `${withholding} download`;
      const asked = new Set<string>();
      let fetches = 0;
      let everyAsked: () => void = () => {};
      const reading = new Promise<void>((resolve) => {
        everyAsked = resolve;
      });
      const refusing = new Replica(join(stores, `stored-${run}-${withholding}`, "store.db"), url, {
        withheld: (fetched) => {
          fetches += 1;
          asked.add(fetched);
          if (asked.size >= withFiles) everyAsked();
        },
      });
      await refusing.open(true);
      await refusing.withhold(withholding);
      asked.clear();
      const answers: Url[][] = [];
      const unwatchRefused = refusing.watch<Url[]>(urls, { run }, (answer) => answers.push(answer));
      refusing.network.cut();
      refusing.network.raise();
      await bounded(`every file's download to answer ${withholding}`, reading);
      await bounded(
        `the device to settle with files whose downloads answer ${withholding}`,
        refusing.idle(),
      );
      const shownOnline = answers.length;
      const settled = fetches;
      for (let at = 0; at < PULLS; at += 1) await refusing.mutation(jobs.jobsSchedule, { n: 1 });
      await bounded(`the device to settle after ${PULLS} local commits`, refusing.idle());
      const pulled = fetches - settled;
      refusing.network.cut();
      const offline = await failed(() => refusing.query(urls, { run }));
      await refusing.withhold("read");
      refusing.network.raise();
      await bounded(
        `every file's URL once its download reads, after answering ${withholding}`,
        refusing
          .until<Url[]>(
            urls,
            { run },
            (answer) => answer.length === withFiles && answer.every(({ url }) => url !== null),
          )
          .then(() => {}),
      );
      unwatchRefused();
      await refusing.destroy();
      refusedDownloads[withholding] = {
        fetched: asked.size,
        fetchedByPulls: pulled,
        fetchedPerPull: pulled / PULLS,
        shownOnline,
        offline: offline ?? null,
      };
      if (
        answers.some((answer) => answer.some(({ url }) => url === null)) ||
        offline !== "EMBEDDED_UNHELD" ||
        pulled > withFiles
      )
        failures.push(`${withholding} download: ${JSON.stringify(refusedDownloads[withholding])}`);
    }

    stage = "held missing";
    const heldRun = `${run}-held`;
    await hosted.mutation(store, { run: heldRun, n: 0, bytes: of(0), type: "" });
    let heldAsked: () => void = () => {};
    const heldAsking = new Promise<void>((resolve) => {
      heldAsked = resolve;
    });
    const holding = new Replica(join(stores, `stored-${run}-held`, "store.db"), url, {
      withheld: () => heldAsked(),
    });
    await holding.open(true);
    await holding.withhold("read");
    const heldAnswers: Url[][] = [];
    const unwatchHeld = holding.watch<Url[]>(urls, { run: heldRun }, (answer) =>
      heldAnswers.push(answer),
    );
    await bounded(
      "the held run's first URL",
      holding
        .until<Url[]>(
          urls,
          { run: heldRun },
          (answer) => answer.length === 1 && answer.every(({ url }) => url !== null),
        )
        .then(() => {}),
    );
    await holding.withhold("missing");
    await hosted.mutation(store, { run: heldRun, n: 1, bytes: of(1), type: "" });
    await bounded("the held run's second file's download to answer missing", heldAsking);
    let committed = 0;
    await bounded(
      `${PULLS} local commits while a watch that answered meets a missing file`,
      (async () => {
        for (let at = 0; at < PULLS; at += 1) {
          await holding.mutation(jobs.jobsSchedule, { n: 1 });
          committed += 1;
        }
      })(),
    );
    unwatchHeld();
    await holding.destroy();
    const heldMissing = { committed, answers: heldAnswers.length };
    if (committed !== PULLS || heldAnswers.some((answer) => answer.some(({ url }) => url === null)))
      failures.push(`held missing: ${JSON.stringify(heldMissing)}`);

    stage = "held page";
    const papered = await hosted.mutation(paper, { run: `${run}-page` });
    if (typeof papered !== "string")
      throw new EmbeddedInvariantError("papers:create answered no id");
    const control = `${papered}:ctl`;
    await hosted.mutation(seed, { run: control, count: 2, bytes: 16 });
    await hosted.mutation(bump, { run: control, n: 0, body: "refuse" });
    await hosted.mutation(bump, { run: control, n: 1, body: "skip" });
    const first = await hosted.mutation(paragraphs, { paper: papered, texts: ["ab"] });
    if (!Array.isArray(first) || typeof first[0] !== "string")
      throw new EmbeddedInvariantError("papers:seed answered no id");
    await hosted.mutation(order, { paper: papered, ids: first });
    const paging = new Replica(join(stores, `stored-${run}-page`, "store.db"), url);
    await paging.open(true);
    let shownPage: Paged | undefined;
    let shownOutline: string[] | undefined;
    let blocks = 1;
    let pageMatched: () => void = () => {};
    const pageShows = () =>
      shownPage !== undefined &&
      shownOutline !== undefined &&
      shownPage.page.length === blocks &&
      shownOutline.length === blocks;
    const unwatchPage = paging.watch<Paged>(
      paged,
      { paper: papered, paginationOpts: { numItems: 4 * AFTER, cursor: null } },
      (answer) => {
        shownPage = answer;
        if (pageShows()) pageMatched();
      },
    );
    let outlineMoved: () => void = () => {};
    const unwatchOutline = paging.watch<string[]>(outline, { paper: papered }, (answer) => {
      shownOutline = answer;
      outlineMoved();
      if (pageShows()) pageMatched();
    });
    const refiled = ({ block, written }: { block: string; written: boolean }) =>
      new Promise<void>((resolve) => {
        outlineMoved = () => {
          if (shownOutline !== undefined && shownOutline.includes(block) === written) resolve();
        };
        outlineMoved();
      });
    const matched = () =>
      new Promise<void>((resolve) => {
        pageMatched = resolve;
        if (pageShows()) resolve();
      });
    await bounded(
      "the paper to land",
      paging.hold(titled, { paper: papered }, (held) => held !== null).then(() => {}),
    );
    await bounded("the page's first answer", matched());
    const resolved: { write: string; ms: number }[] = [];
    let last: string = first[0];
    let created: { block: string; written: boolean } | undefined;
    const timed = async (write: string, gate: number) => {
      if (created !== undefined)
        await bounded("the last split's block to refile or land", refiled(created));
      const from = performance.now();
      await bounded(
        `the ${write} split to resolve`,
        paging.mutation(split, { id: last, at: 1, base: "ab", gate }).then(
          (answer) => {
            if (typeof answer !== "string") return;
            created = { block: answer, written: gate === 2 };
            if (gate === 2) last = answer;
          },
          () => {},
        ),
      );
      resolved.push({ write, ms: Math.round(performance.now() - from) });
    };
    await timed("refused", 0);
    await timed("unwritten", 1);
    for (let at = 0; at < AFTER; at += 1) await timed("after", 2);
    blocks += AFTER;
    await bounded("the page to show the deployment's blocks", matched());
    unwatchPage();
    unwatchOutline();
    await paging.destroy();
    const heldPage = {
      resolved,
      blocks: shownPage?.page.length,
      outline: shownOutline?.length,
    };
    if (!pageShows()) failures.push(`held page: ${JSON.stringify(heldPage)}`);

    stage = "refused transfers";
    const refusedRun = `${run}-refused`;
    await hosted.mutation(store, { run: refusedRun, n: 0, bytes: of(0), type: "" });
    let downloadRefused: () => void = () => {};
    const downloadsRefused = new Promise<void>((resolve) => {
      downloadRefused = resolve;
    });
    let uploadsTried = 0;
    let retriedAt = 2;
    let uploadRetried: () => void = () => {};
    let uploadsRetried = new Promise<void>((resolve) => {
      uploadRetried = resolve;
    });
    const unreachable = new Replica(join(stores, `stored-${run}-refused`, "store.db"), url, {
      withheld: () => downloadRefused(),
      sent: () => {
        uploadsTried += 1;
        if (uploadsTried >= retriedAt) uploadRetried();
      },
    });
    await unreachable.open(true);
    await unreachable.withhold("refused");
    const unreachableAnswers: Url[][] = [];
    const unreachableErrors: string[] = [];
    const unwatchUnreachable = unreachable.watch<Url[]>(
      urls,
      { run: refusedRun },
      (answer) => unreachableAnswers.push(answer),
      (error) => unreachableErrors.push(String(error).slice(0, 200)),
    );
    await bounded("the deployment's file's download to be refused", downloadsRefused);
    await unreachable.action(files.fileAttached, { run: refusedRun, n: 1, bytes: of(1) });
    await bounded("the device's own upload to be refused and tried again", uploadsRetried);
    const replicationStatus = text(record(record(unreachable.state())?.replication)?.status);
    const shownRefused = unreachableAnswers.length;
    unwatchUnreachable();
    await unreachable.close();
    retriedAt = uploadsTried + 1;
    uploadsRetried = new Promise<void>((resolve) => {
      uploadRetried = resolve;
    });
    await unreachable.open(true);
    await unreachable.withhold("refused");
    const unwatchReopened = unreachable.watch<Url[]>(
      urls,
      { run: refusedRun },
      (answer) => unreachableAnswers.push(answer),
      (error) => unreachableErrors.push(String(error).slice(0, 200)),
    );
    await bounded("the reopened device's upload to be refused again", uploadsRetried);
    const reopenedStatus = text(record(record(unreachable.state())?.replication)?.status);
    const shownReopened = unreachableAnswers.length - shownRefused;
    await unreachable.withhold("read");
    await bounded(
      "both files' URLs once the transfers read",
      unreachable
        .until<Url[]>(
          urls,
          { run: refusedRun },
          (answer) => answer.length === 2 && answer.every(({ url }) => url !== null),
        )
        .then(() => {}),
    );
    await bounded("the device's own file to land", unreachable.idle());
    unwatchReopened();
    await unreachable.destroy();
    const refusedThere = (await hosted.query(list, { run: refusedRun })) as Listed[];
    const refusedTransfers = {
      uploadsTried,
      replication: replicationStatus ?? null,
      shownWhileRefused: shownRefused,
      reopened: reopenedStatus ?? null,
      shownReopened,
      errors: unreachableErrors,
      rowsThere: refusedThere.map(({ n, size }) => ({ n, size })),
    };
    if (
      unreachableErrors.length > 0 ||
      unreachableAnswers.some((answer) => answer.some(({ url }) => url === null)) ||
      replicationStatus !== "online" ||
      reopenedStatus !== "online" ||
      JSON.stringify(refusedThere.map(({ n, size }) => [n, size])) !==
        JSON.stringify([
          [0, held(0).length],
          [1, held(1).length],
        ])
    )
      failures.push(`refused transfers: ${JSON.stringify(refusedTransfers)}`);

    stage = "refused bind";
    const bindRun = `${run}-bind`;
    let binds = 0;
    const binding = new Replica(join(stores, `stored-${run}-bind`, "store.db"), url, {
      sent: () => {
        binds += 1;
      },
    });
    await binding.open(true);
    await binding.withhold("read");
    const unwatchBinding = binding.watch<Listed[]>(list, { run: bindRun }, () => {});
    await bounded("the binding device to come online", binding.idle());
    const refusedBefore = await binding.tamper("binds");
    const diagnosed = () => binding.split.get("remote.tick.pull.diagnostics") ?? 0;
    const diagnosedBefore = diagnosed();
    await binding.mutation(store, { run: bindRun, n: 0, bytes: of(0), type: "" });
    await bounded(
      "the refused binding's upload to post again and land",
      binding
        .reach((state) => {
          return (
            binds >= 2 && state.replication.status === "online" && state.replication.sync === "idle"
          );
        })
        .then(() => {}),
    );
    const bindingRefused = (await binding.tamper(null)) - refusedBefore;
    const bindingSettled = binding.settled.findLast(
      (held) => held.function === "attachments:store",
    );
    const bindingThere = (await hosted.query(list, { run: bindRun })) as Listed[];
    unwatchBinding();
    await binding.destroy();
    const refusedBind = {
      refused: bindingRefused,
      posts: binds,
      diagnostics: diagnosed() - diagnosedBefore,
      outcome: bindingSettled?.outcome ?? null,
      rowsThere: bindingThere.length,
    };
    if (
      refusedBind.refused !== 1 ||
      refusedBind.posts < 2 ||
      refusedBind.diagnostics !== 0 ||
      refusedBind.outcome !== "applied" ||
      refusedBind.rowsThere !== 1
    )
      failures.push(`refused bind: ${JSON.stringify(refusedBind)}`);

    const tables = schema.analysis.storeSchema.tables;
    const walkOf = (name: string) =>
      Walk.compile(tables.find((table) => table.name === name)?.document);
    const folder = (entries: number) => ({
      run,
      n: 0,
      values: Object.fromEntries(
        Array.from({ length: entries }, (_, at) => [`k${at}`, at % 2 === 0 ? ids[0] : "plain"]),
      ),
      pages: Array.from({ length: entries }, (_, at) => ({ file: ids[1], caption: `c${at}` })),
      cover: { file: ids[3] },
    });
    const walk = {
      folder: StoredCheck.#walked(walkOf("folders"), folder(WALKED)),
      folder10x: StoredCheck.#walked(walkOf("folders"), folder(10 * WALKED)),
      attachment: StoredCheck.#walked(walkOf("attachments"), { run, n: 0, file: ids[0] }),
      untyped: StoredCheck.#walked(walkOf("flags"), { run }),
    };
    if (walk.untyped.reads !== 0)
      failures.push(`nested: the walk of a row typing no id reads ${walk.untyped.reads} times`);
    const nested = {
      errors: nestedErrors,
      copies: nestedCopies,
      received: receivedOffline,
      keptMinted,
      keptHosted,
      unnamedHeld: unnamedHeld[0],
      normalized: { pending, pendingThere, settled, settledThere },
      walk,
    };

    unwatch();
    await device.destroy();
    clearTimeout(guard);
    for (const failure of failures) console.error(`stored: ${failure}`);
    const storedBytes = FILES.reduce((sum, { size }) => sum + size, 0);
    const postedBytes = posted.reduce((sum, size) => sum + size, 0);
    const row: Row = {
      browser: "node",
      scale,
      workload: "stored",
      ops: FILES.length,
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
      deviceSyscalls: syscalls,
      walks,
      nested,
      pending: pendingFiles,
      garbledUpload,
      refusedDownloads,
      heldMissing,
      heldPage,
      refusedTransfers,
      refusedBind,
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

  /**
   * Whether the device's rows are the deployment's, each `_id` the deployment's or the id this
   * device minted the row under, which it reads for the store's life ({@link First}).
   */
  static #same(
    this: void,
    here: readonly object[],
    there: readonly object[],
    table: string,
  ): boolean {
    return (
      here.length === there.length &&
      here.every((row, at) => {
        const theirs = there[at];
        if (theirs === undefined) return false;
        const mine = String(Reflect.get(row, "_id"));
        if (mine !== Reflect.get(theirs, "_id") && Minted.owner(mine) !== table) return false;
        return JSON.stringify({ ...row, _id: "" }) === JSON.stringify({ ...theirs, _id: "" });
      })
    );
  }

  /** The SHA-256 of the file `fileSalted` stores of `bytes` bytes salted `salt`. */
  static #salted(this: void, bytes: number, salt: string): Buffer {
    const page = `convex-embedded ${salt} `.padEnd(4096, ".");
    return createHash("sha256")
      .update(page.repeat(Math.floor(bytes / page.length)) + page.slice(0, bytes % page.length))
      .digest();
  }

  /**
   * The property reads the schema walk makes of `value` (every trap of a proxy over each object it
   * reaches), and the ids it finds.
   */
  static #walked(this: void, walk: Walk, value: unknown): { reads: number; found: number } {
    let reads = 0;
    const wrap = (held: unknown): unknown =>
      typeof held !== "object" || held === null
        ? held
        : new Proxy(held, {
            get: (target, key, receiver) => {
              reads += 1;
              return wrap(Reflect.get(target, key, receiver));
            },
            has: (target, key) => {
              reads += 1;
              return Reflect.has(target, key);
            },
            ownKeys: (target) => {
              reads += 1;
              return Reflect.ownKeys(target);
            },
            getOwnPropertyDescriptor: (target, key) => {
              reads += 1;
              return Reflect.getOwnPropertyDescriptor(target, key);
            },
          });
    const found = walk.references(wrap(value)).length;
    return { reads, found };
  }
}
