import { embeddedSchema } from "virtual:convex-embedded";
import { embeddedIdentity } from "virtual:convex-embedded/identity";

import { ProcessClient } from "../../src/client/process";
import { EMBEDDED_UNAUTHENTICATED_IDENTITY_KEY } from "../../src/contract/wire";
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
}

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
 * a second principal gets a slot and key of its own; the first's key is unchanged after it.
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
   * Opens the store in the partition `identity`, until its device key is named: under the bench
   * application's client when `client`, the store alone, turned by one call, otherwise.
   */
  private async open(
    step: string,
    identity: string,
    client = false,
  ): Promise<{ store: NativeStore; counted: Counted; client?: Cleared }> {
    const counted = new Counted(this.host.slot(this.host.path));
    let addon: CoreAddon | undefined;
    let turns = 0;
    let keyed = false;
    const Store: NativeArtifactStore = {
      open: async (...args) => {
        const opened = await this.host.Store.open(...args);
        addon = opened;
        return {
          ...(opened.room === undefined ? {} : { room: opened.room }),
          call: (mono, wall, request, tail) => opened.call(mono, wall, request, tail),
          exchange: (mono, wall, inputs) => {
            if (!keyed) turns += 1;
            return opened.exchange(mono, wall, inputs);
          },
          close: (mono, wall) => opened.close(mono, wall),
        };
      },
    };
    const start = getTimerTime();
    const store = await NativeStore.open(Store, this.host.path, counted, this.host.path, identity);
    const opened = client ? await this.client(store) : undefined;
    if (opened === undefined) await store.identity.read();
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
