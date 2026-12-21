import { embeddedSchema } from "virtual:convex-embedded";
import { embeddedIdentity } from "virtual:convex-embedded/identity";

import { ProcessClient } from "../../src/client/process";
import {
  CURRENT_WIRE_CONTRACT_ID,
  EMBEDDED_UNAUTHENTICATED_IDENTITY_KEY,
} from "../../src/contract/wire";
import { Hex } from "../../src/lib/digest";
import { getTimerTime } from "../../src/lib/time";
import type { CoreAddon } from "../../src/storage/loop";
import { type NativeArtifactStore, NativeStore } from "../../src/storage/native";
import { storeSlot, type Slot } from "../../src/storage/slot";
import type { Placed } from "../../src/storage/types";
import * as jobs from "../linear/local/jobs";
import { Counted } from "./counted";
import type { Key, Foreign } from "../../../../docs/spec/storage/cipher.md";
import type { Slot as Rule } from "../../../../docs/spec/sync/keys.yaml";

/** What one host gives the gate: its store, its slot, and the key an endpoint opens under. */
export interface SlotHost {
  readonly name: string;
  readonly Store: NativeArtifactStore;
  /** The store's path, which every step opens. */
  readonly path: string;
  /** The host's own slot for the store at `path`, as its product opens it. */
  slot(path: string): Slot;
  /** The key an endpoint opened over `addon` names itself by, the endpoint closed again. */
  endpoint(addon: CoreAddon): Uint8Array;
  /** The bench application's pack, placed where the core maps it. */
  place(): Promise<Placed>;
  /**
   * Cuts the file of the slot `name` beside the store at `path` to its first `size` bytes,
   * answering what puts its bytes back.
   */
  tear(path: string, name: string, size: number): Promise<() => Promise<void>>;
  /**
   * Leaves beside the slot `name` of the store at `path` the copy a crash in its fill leaves
   * apart, answering whether that copy is still there.
   */
  strand(path: string, name: string): Promise<() => Promise<boolean>>;
  /** Deletes the closed store at `path` as the host's reset does: its files, then its slots. */
  reset(path: string): Promise<void>;
  /** Copies the closed store at `path` to `to`, its files alone and none of its slots. */
  copy(path: string, to: string): Promise<void>;
  /**
   * Makes the slot `name` beside the store at `path` fail its reads with an error that is not its
   * absence, answering what makes it readable again; a host that has no such failure to make omits
   * it.
   */
  readonly unavailable?: (path: string, name: string) => Promise<() => Promise<void>>;
  /**
   * Drops the wrapping key the slots beside the store at `path` are sealed under, as a restore to
   * another device or a cleared IndexedDB does; a host whose slots have none omits it.
   */
  readonly lose?: (path: string) => Promise<void>;
  /** The digest of each of the store's files at `path`, none of its slots, by file name. */
  readonly files?: (path: string) => Promise<ReadonlyMap<string, string>>;
}

/** The inputs a turn can open with, by their tag (`CoreInput`), named in a row's trace. */
const INPUTS = [
  "start",
  "stop",
  "flush",
  "fence",
  "reset",
  "close",
  "watch",
  "unwatch",
  "unheld",
  "commit",
  "call",
  "abandon",
  "install",
  "fetched",
  "arrive",
  "attach",
  "ack",
  "keep",
  "gone",
  "ended",
  "heard",
  "auth",
  "retire",
  "jobs",
  "stage",
  "write",
  "open",
  "release",
  "connected",
  "frame",
  "closed",
  "token",
  "uploaded",
  "downloaded",
  "network",
  "found",
  "browsed",
  "endpoint",
  "slotted",
  "filled",
];

/**
 * The deployments a store is started against: every step but the deployments' stands in the
 * first; the deployments' steps open the first principal in two more.
 */
const DEPLOYMENTS = ["https://slot.invalid", "https://slot-a.invalid", "https://slot-b.invalid"];

/** The client the first open runs, whose `clear` the gate makes. */
interface Cleared {
  clear(): Promise<void>;
  close(): Promise<void>;
  mutation(reference: typeof jobs.jobsSchedule, args: { n: number }): Promise<unknown>;
  query(reference: typeof jobs.jobsFirst): Promise<unknown>;
}

/** One step of the gate: its slot's counts and what the store named. */
export interface SlotRow {
  readonly step: string;
  readonly reads: number;
  readonly writes: number;
  /** The store key's slot's reads and writes ({@link Key}). */
  readonly stored: { readonly reads: number; readonly writes: number };
  /** The jobs the store held once open, where the row read them. */
  readonly jobs?: number;
  /** The core's turns from the open to its `keyed`. */
  readonly turns: number;
  /** Each of those turns by the input it opened with, `call` for a store call's. */
  readonly trace: readonly string[];
  readonly key: string;
  /** Whether an endpoint over the store opened under the same key. */
  readonly endpoint: boolean;
  readonly readMs: number;
  readonly writeMs: number;
  /** From the store's open to its device key. */
  readonly keyedMs: number;
}

export interface SlotReport {
  readonly host: string;
  readonly rows: readonly SlotRow[];
  readonly failures: readonly string[];
}

/**
 * The S1 gate (docs/spec/sync/keys.yaml, Slot) on one host: a first open fills its principal's
 * slot once; a clear keeps the key and touches no slot; a reopen reads it once and writes nothing;
 * a second principal gets a slot and key of its own; the first's key is unchanged after it; the
 * first principal started against two other deployments gets a slot and key in each, each kept
 * across a reopen; a slot neither absent nor whole, or one the platform fails, is refused and
 * empties no store; a lost wrapping key empties the store once, which then opens; a reset clears
 * every slot beside the store, so it opens a fresh device.
 */
export class SlotGate {
  private readonly rows: SlotRow[] = [];
  private readonly failures: string[] = [];

  constructor(private readonly host: SlotHost) {}

  async run(): Promise<SlotReport> {
    const first = EMBEDDED_UNAUTHENTICATED_IDENTITY_KEY;
    const second = `ik_${Hex.encode(crypto.getRandomValues(new Uint8Array(32)))}`;
    const opened = await this.open("first open", first, true);
    const { reads, writes, readMs, writeMs } = opened.counted;
    const before = opened.store.host.device.get();
    const start = getTimerTime();
    await opened.client?.clear();
    const after = opened.store.host.device.get();
    this.rows.push({
      step: "clear",
      reads: opened.counted.reads - reads,
      writes: opened.counted.writes - writes,
      stored: { reads: 0, writes: 0 },
      turns: 0,
      trace: [],
      key: after === undefined ? "" : Hex.encode(after),
      endpoint: false,
      readMs: opened.counted.readMs - readMs,
      writeMs: opened.counted.writeMs - writeMs,
      keyedMs: getTimerTime() - start,
    });
    if (before === undefined || after === undefined || Hex.encode(before) !== Hex.encode(after))
      this.failures.push("clear: the device key changed");
    await opened.client?.close();
    const reopened = await this.open("reopen", first);
    await reopened.store.close();
    const other = await this.open("second principal", second);
    await other.store.close();
    const back = await this.open("first again", first);
    await back.store.close();
    await this.deployments(first);
    await this.torn("empty", 0);
    await this.torn("short", 7);
    await this.copied(first);
    const { unavailable } = this.host;
    if (unavailable !== undefined)
      await this.refused("unavailable", first, () =>
        unavailable(this.host.path, storeSlot(this.host.path)),
      );
    for (const [kind, size] of [
      ["empty", 0],
      ["short", 7],
    ] as const)
      await this.refused(`store slot ${kind}`, first, () =>
        this.host.tear(this.host.path, storeSlot(this.host.path), size),
      );
    await this.lost(first);
    await this.reset(first);
    await this.stranded();
    this.expect("first open", { reads: 1, writes: 1 });
    this.stores("first open", { reads: 1, writes: 1 });
    for (const step of ["reopen", "second principal", "first again"])
      this.stores(step, { reads: 1, writes: 0 });
    this.expect("clear", { reads: 0, writes: 0 });
    for (const step of ["reopen", "first again"]) this.expect(step, { reads: 1, writes: 0 });
    this.expect("second principal", { reads: 1, writes: 1 });
    const keys = new Map(this.rows.map((row) => [row.step, row.key]));
    for (const step of ["clear", "reopen", "first again"])
      if (keys.get(step) !== keys.get("first open"))
        this.failures.push(`${step}: the first principal's key changed`);
    if (keys.get("second principal") === keys.get("first open"))
      this.failures.push("second principal: shares the first principal's key");
    for (const row of this.rows)
      if (row.step !== "clear" && !row.endpoint)
        this.failures.push(`${row.step}: the endpoint opened under another key`);
    return { host: this.host.name, rows: this.rows, failures: this.failures };
  }

  /**
   * The principal `identity` in a store started against each of two other deployments in turn,
   * then each again: one key each, never the other's or the first deployment's, kept across a
   * reopen and across another spelling of the same origin.
   */
  private async deployments(identity: string): Promise<void> {
    const [, a, b] = DEPLOYMENTS;
    if (a === undefined || b === undefined) return;
    for (const [step, deployment] of [
      ["deployment a", a],
      ["deployment b", b],
      ["deployment a again", a],
      ["deployment b again", b],
      ["deployment a spelled again", `${a.toUpperCase()}:443/`],
    ] as const) {
      const opened = await this.open(step, identity, false, deployment);
      await opened.store.close();
    }
    this.expect("deployment a", { reads: 1, writes: 1 });
    this.expect("deployment b", { reads: 1, writes: 1 });
    this.expect("deployment a again", { reads: 1, writes: 0 });
    this.expect("deployment b again", { reads: 1, writes: 0 });
    this.expect("deployment a spelled again", { reads: 1, writes: 0 });
    const keys = new Map(this.rows.map((row) => [row.step, row.key]));
    if (keys.get("deployment a") === keys.get("deployment b"))
      this.failures.push("deployment b: shares deployment a's key");
    for (const step of ["deployment a", "deployment b"])
      if (keys.get(step) === keys.get("first open"))
        this.failures.push(`${step}: shares the first deployment's key`);
    for (const step of ["deployment a", "deployment b"])
      if (keys.get(`${step} again`) !== keys.get(step))
        this.failures.push(`${step} again: the key changed across a reopen`);
    if (keys.get("deployment a spelled again") !== keys.get("deployment a"))
      this.failures.push(
        "deployment a spelled again: another spelling of its origin got another key",
      );
  }

  /**
   * A closed store's files copied to a second store beside it, which has a slot of its own
   * ({@link Foreign}): the copy's open draws a key of its own and reads nothing the original held.
   */
  private async copied(identity: string): Promise<void> {
    const written = await this.open("copied: write", identity, true);
    await written.client?.mutation(jobs.jobsSchedule, { n: 1 });
    const held = Number(await written.client?.query(jobs.jobsFirst));
    await written.client?.close();
    const to = `${this.host.path}-copy`;
    await this.host.copy(this.host.path, to);
    const copy = await this.open("copied: open", identity, true, undefined, to);
    const read = Number(await copy.client?.query(jobs.jobsFirst));
    await copy.client?.close();
    this.held("copied: write", held);
    this.held("copied: open", read);
    if (held !== 1) this.failures.push(`copied: the original held ${held} jobs, not 1`);
    if (read !== 0) this.failures.push(`copied: the copy read ${read} of the original's jobs`);
    this.stores("copied: open", { reads: 1, writes: 1 });
  }

  /**
   * The store key's slot unreadable for a reason other than its absence ({@link Key}), as `broken`
   * leaves it: the platform failing its read, or a slot neither absent nor whole. The open is
   * refused `EMBEDDED_STORAGE` and writes nothing, the store's files byte for byte as they were
   * where the host reads them, and once the slot reads again the store opens under its key and
   * reads every row it held: no store is emptied.
   */
  private async refused(
    label: string,
    identity: string,
    broken: () => Promise<() => Promise<void>>,
  ): Promise<void> {
    const { files } = this.host;
    const written = await this.open(`${label}: write`, identity, true);
    await written.client?.mutation(jobs.jobsSchedule, { n: 1 });
    const held = Number(await written.client?.query(jobs.jobsFirst));
    await written.client?.close();
    const before = await files?.(this.host.path);
    const restore = await broken();
    let refusal: string;
    try {
      const store = await NativeStore.open(
        this.host.Store,
        this.host.path,
        this.host.slot(this.host.path),
        this.host.path,
        identity,
      );
      await store.close();
      refusal = "opened";
    } catch (error) {
      const code: unknown = Reflect.get(Object(Reflect.get(Object(error), "data")), "code");
      refusal = typeof code === "string" ? code : `untyped: ${String(error)}`;
    } finally {
      await restore();
    }
    const after = await files?.(this.host.path);
    const changed =
      before === undefined || after === undefined
        ? []
        : [...new Set([...before.keys(), ...after.keys()])].filter(
            (file) => before.get(file) !== after.get(file),
          );
    const reopened = await this.open(`${label}: reopen`, identity, true);
    const read = Number(await reopened.client?.query(jobs.jobsFirst));
    await reopened.client?.close();
    this.held(`${label}: write`, held);
    this.held(`${label}: reopen`, read);
    if (refusal !== "EMBEDDED_STORAGE")
      this.failures.push(`${label}: the open answered ${refusal}, not EMBEDDED_STORAGE`);
    if (changed.length > 0)
      this.failures.push(`${label}: the refused open changed ${changed.join(", ")}`);
    if (read !== held)
      this.failures.push(`${label}: the reopen read ${read} of the ${held} jobs it held`);
    this.stores(`${label}: reopen`, { reads: 1, writes: 0 });
  }

  /**
   * The wrapping key the slots are sealed under lost ({@link Foreign}): the next open reads both
   * slots empty and fills each once, the store emptied under its fresh key, the device under a new
   * key; the open after keeps both and reads what was written since.
   */
  private async lost(identity: string): Promise<void> {
    const { lose } = this.host;
    if (lose === undefined) return;
    const written = await this.open("lost: write", identity, true);
    await written.client?.mutation(jobs.jobsSchedule, { n: 1 });
    const held = Number(await written.client?.query(jobs.jobsFirst));
    await written.client?.close();
    await lose(this.host.path);
    const opened = await this.open("lost: open", identity, true).catch((error: unknown) => {
      this.failures.push(`lost: the store is stuck: ${String(error)}`);
      return undefined;
    });
    if (opened === undefined) return;
    const emptied = Number(await opened.client?.query(jobs.jobsFirst));
    await opened.client?.mutation(jobs.jobsSchedule, { n: 1 });
    await opened.client?.close();
    const reopened = await this.open("lost: reopen", identity, true);
    const read = Number(await reopened.client?.query(jobs.jobsFirst));
    await reopened.client?.close();
    this.held("lost: write", held);
    this.held("lost: open", emptied);
    this.held("lost: reopen", read);
    if (held !== 1) this.failures.push(`lost: the store held ${held} jobs, not 1`);
    if (emptied !== 0) this.failures.push(`lost: the open read ${emptied} jobs a lost key sealed`);
    if (read !== 1)
      this.failures.push(`lost: the reopen read ${read} jobs, not the 1 written since`);
    this.stores("lost: open", { reads: 1, writes: 1 });
    this.expect("lost: open", { reads: 1, writes: 1 });
    this.stores("lost: reopen", { reads: 1, writes: 0 });
    this.expect("lost: reopen", { reads: 1, writes: 0 });
    const keys = new Map(this.rows.map((row) => [row.step, row.key]));
    if (keys.get("lost: open") === keys.get("lost: write"))
      this.failures.push("lost: the device kept a key its lost slot sealed");
    if (keys.get("lost: reopen") !== keys.get("lost: open"))
      this.failures.push("lost: the refilled device key was not kept");
  }

  /**
   * A reset of the store ({@link Key}): its files go, then every slot beside them, so the open
   * after fills a fresh store key and a fresh device key and reads none of the jobs it held; the
   * open after that keeps both.
   */
  private async reset(identity: string): Promise<void> {
    const written = await this.open("reset: write", identity, true);
    await written.client?.mutation(jobs.jobsSchedule, { n: 1 });
    const held = Number(await written.client?.query(jobs.jobsFirst));
    await written.client?.close();
    await this.host.reset(this.host.path);
    const opened = await this.open("reset: open", identity, true);
    const emptied = Number(await opened.client?.query(jobs.jobsFirst));
    await opened.client?.close();
    const kept = await this.open("reset: reopen", identity, true);
    await kept.client?.close();
    this.held("reset: write", held);
    this.held("reset: open", emptied);
    if (held < 1) this.failures.push(`reset: the store held ${held} jobs before its reset`);
    if (emptied !== 0) this.failures.push(`reset: the reset store read ${emptied} jobs`);
    this.stores("reset: open", { reads: 1, writes: 1 });
    this.expect("reset: open", { reads: 1, writes: 1 });
    this.stores("reset: reopen", { reads: 1, writes: 0 });
    this.expect("reset: reopen", { reads: 1, writes: 0 });
    const keys = new Map(this.rows.map((row) => [row.step, row.key]));
    if (keys.get("reset: open") === keys.get("reset: write"))
      this.failures.push("reset: the device kept the key its reset cleared");
    if (keys.get("reset: reopen") !== keys.get("reset: open"))
      this.failures.push("reset: the fresh device key was not kept");
  }

  /**
   * The copy a crash in a fill left apart beside its slot ({@link Rule}): the slot's next read,
   * fill or empty removes it, a fill the slot refuses for the seed it holds among them, so no copy
   * outlives the slot's empty.
   */
  private async stranded(): Promise<void> {
    const slot = this.host.slot(this.host.path);
    const name = "stranded";
    const left: string[] = [];
    const steps: readonly (readonly [string, () => Promise<unknown>])[] = [
      ["empty", () => slot.empty(name)],
      ["read", () => slot.read(name)],
      ["fill", () => slot.fill(name, new Uint8Array(32))],
      ["refused fill", () => slot.fill(name, new Uint8Array(32)).catch(() => undefined)],
    ];
    for (const [step, act] of steps) {
      const there = await this.host.strand(this.host.path, name);
      await act();
      if (await there()) left.push(step);
    }
    await slot.empty(name);
    if (left.length > 0)
      this.failures.push(`stranded: a fill's copy outlived the slot's ${left.join(", ")}`);
  }

  /** Names the jobs the store held at `step`. */
  private held(step: string, count: number): void {
    const at = this.rows.findIndex((row) => row.step === step);
    const row = this.rows[at];
    if (row !== undefined) this.rows[at] = { ...row, jobs: count };
  }

  /**
   * A principal's filled device slot cut to `size` bytes, which no fill leaves: the next open's
   * read of it fails, and it is neither filled again nor read empty; once its bytes are back, the
   * open after reads the key it held and writes nothing.
   */
  private async torn(kind: string, size: number): Promise<void> {
    const identity = `ik_${Hex.encode(crypto.getRandomValues(new Uint8Array(32)))}`;
    const filled = await this.open(`torn ${kind}: fill`, identity);
    await filled.store.close();
    const name = filled.counted.name;
    if (name === undefined) return void this.failures.push(`torn ${kind}: no slot was read`);
    const restore = await this.host.tear(this.host.path, name, size);
    const refused = await this.open(`torn ${kind}: refused`, identity).then(
      async (opened) => {
        await opened.store.close();
        return false;
      },
      (error: unknown) => String(error).includes("the slot failed"),
    );
    await restore();
    if (!refused) this.failures.push(`torn ${kind}: the torn slot was read as a key`);
    const kept = await this.open(`torn ${kind}: reopen`, identity);
    await kept.store.close();
    this.expect(`torn ${kind}: fill`, { reads: 1, writes: 1 });
    this.expect(`torn ${kind}: reopen`, { reads: 1, writes: 0 });
    const keys = new Map(this.rows.map((row) => [row.step, row.key]));
    if (keys.get(`torn ${kind}: reopen`) !== keys.get(`torn ${kind}: fill`))
      this.failures.push(`torn ${kind}: the key it held was not kept`);
  }

  /**
   * Opens the store in the partition `identity`, started offline against `deployment`, until its
   * device key is named: under the bench application's client when `client`, the store alone
   * otherwise.
   */
  private async open(
    step: string,
    identity: string,
    client = false,
    deployment = DEPLOYMENTS[0] ?? "",
    path = this.host.path,
  ): Promise<{ store: NativeStore; counted: Counted; client?: Cleared }> {
    const counted = new Counted(this.host.slot(path), storeSlot(path));
    let addon: CoreAddon | undefined;
    let turns = 0;
    const trace: string[] = [];
    let keyed = false;
    const Store: NativeArtifactStore = {
      open: async (...args) => {
        const opened = await this.host.Store.open(...args);
        addon = opened;
        return {
          ...(opened.room === undefined ? {} : { room: opened.room }),
          call: (mono, wall, request, tail) => {
            if (!keyed) trace.push("call");
            return opened.call(mono, wall, request, tail);
          },
          exchange: (mono, wall, inputs) => {
            if (!keyed) {
              turns += 1;
              const tag = inputs[0];
              trace.push(tag === undefined ? "none" : (INPUTS[tag] ?? `input ${tag}`));
            }
            return opened.exchange(mono, wall, inputs);
          },
          close: (mono, wall) => opened.close(mono, wall),
        };
      },
    };
    const start = getTimerTime();
    const store = await NativeStore.open(Store, path, counted, path, identity);
    await store.remote.network(false);
    await store.remote.start({
      url: deployment,
      schemaHash: embeddedSchema.runtimeStoreSchema.hash,
      moduleGraphHash: embeddedIdentity.moduleGraphHash,
      contractId: CURRENT_WIRE_CONTRACT_ID,
    });
    const opened = client ? await this.client(store) : undefined;
    const key = await new Promise<Uint8Array>((resolve, reject) => {
      const held = store.host.device.get();
      if (held !== undefined) return resolve(held);
      const failed = store.host.faulted((span, failure) => {
        if (span !== "slot") return;
        stop();
        failed();
        reject(new Error(`${step}: the slot failed: ${failure.code ?? ""} ${failure.message}`));
      });
      const stop = store.host.device.subscribe((next) => {
        if (next === undefined) return;
        stop();
        failed();
        resolve(next);
      });
    }).catch(async (error: unknown) => {
      await store.close();
      throw error;
    });
    keyed = true;
    const keyedMs = getTimerTime() - start;
    const endpoint =
      addon !== undefined && Hex.encode(this.host.endpoint(addon)) === Hex.encode(key);
    this.rows.push({
      step,
      reads: counted.reads,
      writes: counted.writes,
      stored: { ...counted.stored },
      turns,
      trace,
      key: Hex.encode(key),
      endpoint,
      readMs: counted.readMs,
      writeMs: counted.writeMs,
      keyedMs,
    });
    return { store, counted, ...(opened === undefined ? {} : { client: opened }) };
  }

  private async client(store: NativeStore): Promise<Cleared> {
    const client = new ProcessClient({
      moduleGraphHash: embeddedIdentity.moduleGraphHash,
      store: {
        place: () => this.host.place(),
        schema: embeddedSchema.runtimeStoreSchema,
        delete: async () => undefined,
        open: async () => store,
      },
    });
    await client.open();
    return client;
  }

  /** The store key's slot's counts at `step`: read once at each open, filled once at the first. */
  private stores(step: string, wanted: { reads: number; writes: number }): void {
    const row = this.rows.find((each) => each.step === step);
    if (row === undefined) return void this.failures.push(`${step}: did not run`);
    if (row.stored.reads !== wanted.reads || row.stored.writes !== wanted.writes)
      this.failures.push(
        `${step}: the store slot's ${row.stored.reads} reads and ${row.stored.writes} writes, not ${wanted.reads} and ${wanted.writes}`,
      );
  }

  private expect(step: string, wanted: { reads: number; writes: number }): void {
    const row = this.rows.find((each) => each.step === step);
    if (row === undefined) return void this.failures.push(`${step}: did not run`);
    if (row.reads !== wanted.reads || row.writes !== wanted.writes)
      this.failures.push(
        `${step}: ${row.reads} reads and ${row.writes} writes, not ${wanted.reads} and ${wanted.writes}`,
      );
  }
}
