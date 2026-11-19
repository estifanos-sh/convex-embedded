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
import type { Slot } from "../../src/storage/slot";
import type { Placed } from "../../src/storage/types";
import { Counted } from "./counted";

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
  /** Cuts the file of the slot `name` beside the store at `path` to its first `size` bytes. */
  tear(path: string, name: string, size: number): Promise<void>;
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
}

/** One step of the gate: its slot's counts and what the store named. */
export interface SlotRow {
  readonly step: string;
  readonly reads: number;
  readonly writes: number;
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
 * across a reopen.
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
    this.expect("first open", { reads: 1, writes: 1 });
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
   * A slot torn by a crash mid-fill: a principal's filled slot cut to `size` bytes. The next open
   * reads it empty and fills it once; the open after keeps that key.
   */
  private async torn(kind: string, size: number): Promise<void> {
    const identity = `ik_${Hex.encode(crypto.getRandomValues(new Uint8Array(32)))}`;
    const filled = await this.open(`torn ${kind}: fill`, identity);
    await filled.store.close();
    const name = filled.counted.name;
    if (name === undefined) return void this.failures.push(`torn ${kind}: no slot was read`);
    await this.host.tear(this.host.path, name, size);
    const refilled = await this.open(`torn ${kind}: refill`, identity).catch((error: unknown) => {
      this.failures.push(`torn ${kind}: the device is stuck: ${String(error)}`);
      return undefined;
    });
    if (refilled === undefined) return;
    await refilled.store.close();
    const kept = await this.open(`torn ${kind}: reopen`, identity);
    await kept.store.close();
    this.expect(`torn ${kind}: refill`, { reads: 1, writes: 1 });
    this.expect(`torn ${kind}: reopen`, { reads: 1, writes: 0 });
    const keys = new Map(this.rows.map((row) => [row.step, row.key]));
    if (keys.get(`torn ${kind}: reopen`) !== keys.get(`torn ${kind}: refill`))
      this.failures.push(`torn ${kind}: the refilled key was not kept`);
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
  ): Promise<{ store: NativeStore; counted: Counted; client?: Cleared }> {
    const counted = new Counted(this.host.slot(this.host.path));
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
    const store = await NativeStore.open(Store, this.host.path, counted, this.host.path, identity);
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
      const failed = store.host.faulted((span, error) => {
        if (span !== "slot") return;
        stop();
        failed();
        reject(new Error(`${step}: the slot failed: ${error}`));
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

  private expect(step: string, wanted: { reads: number; writes: number }): void {
    const row = this.rows.find((each) => each.step === step);
    if (row === undefined) return void this.failures.push(`${step}: did not run`);
    if (row.reads !== wanted.reads || row.writes !== wanted.writes)
      this.failures.push(
        `${step}: ${row.reads} reads and ${row.writes} writes, not ${wanted.reads} and ${wanted.writes}`,
      );
  }
}
