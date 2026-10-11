import type { Batch, Dataset } from "./data";
import { RowDecoder } from "./oracle";
import type { IoCount, Memory } from "./probe";
import { opfsBytes, type Durability, type Subject } from "./subject";
import engineUrl from "./worker/engine.ts?worker&url";

const SLOTS = 48;

/**
 * The log-structured engine the store is built on, alone: a hand-written layout of JSON rows over
 * the engine's WASM module in a worker, provisioned as the browser store provisions it. It is an
 * engine-level row, not a product: no schema, no Convex values, no query planner.
 */
export class EngineSubject implements Subject {
  readonly name = "lsm-engine";
  readonly certificate = {
    role: "engine",
    thread: "worker",
    strict: null,
    fence: "log sync in each commit; grouped: one log sync (lsm_flush)",
    rows: "hand-keyed JSON rows and index keys in the engine (no codec, no schema)",
    build: "production",
  } as const;
  /** A comment names its issue by the issue's position. */
  readonly decoder = new RowDecoder((issue) => this.keys[Number(issue)] ?? String(issue));
  private worker: Worker | undefined;
  private next = 0;
  private keys: readonly string[] = [];
  private readonly pending = new Map<
    number,
    { resolve: (value: unknown) => void; reject: (error: Error) => void }
  >();

  constructor(private readonly file: string) {}

  async open(durability: Durability = "grouped"): Promise<void> {
    const worker = new Worker(new URL(engineUrl, import.meta.url), { type: "module" });
    worker.addEventListener("message", (event: MessageEvent) => {
      const { id, result, error } = event.data as { id: number; result: unknown; error?: string };
      const waiter = this.pending.get(id);
      this.pending.delete(id);
      if (error === undefined) waiter?.resolve(result);
      else waiter?.reject(new Error(error));
    });
    this.worker = worker;
    await this.call("open", this.file, durability === "strict");
  }

  async load(dataset: Dataset, batches: readonly Batch[]): Promise<void> {
    this.keyed(dataset);
    await this.call("load", dataset, batches);
  }

  /** The keys the dataset gives its rows, so a reopened subject names a comment's issue. */
  keyed(dataset: Dataset): void {
    this.keys = dataset.issues.map((issue) => issue.key);
  }

  async hydrate(): Promise<unknown> {
    const bytes = (await this.call("hydrate")) as Uint8Array;
    const view = new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength);
    const decoder = new TextDecoder();
    const rows: unknown[] = [];
    for (let at = 0; at < bytes.length;) {
      const length = view.getUint32(at, true);
      rows.push(JSON.parse(decoder.decode(bytes.subarray(at + 4, at + 4 + length))));
      at += 4 + length;
    }
    return rows;
  }

  list(team: string, state: string, limit: number): Promise<unknown> {
    return this.call("list", team, state, limit);
  }

  byLabel(label: number, limit: number): Promise<unknown> {
    return this.call("byLabel", label, limit);
  }

  get(position: number): Promise<unknown> {
    return this.call("get", position);
  }

  detail(position: number): Promise<unknown> {
    return this.call("detail", position);
  }

  assigned(assignee: string, limit: number): Promise<unknown> {
    return this.call("assigned", assignee, limit);
  }

  async update(position: number, priority: number, updatedAt: number): Promise<void> {
    await this.call("update", position, priority, updatedAt);
  }

  async fence(): Promise<void> {
    await this.call("fence");
  }

  /** Closes the engine, which runs its maintenance to its end and syncs. */
  async close(): Promise<void> {
    if (this.worker === undefined) return;
    await this.call("close");
    this.worker.terminate();
    this.worker = undefined;
  }

  size(): Promise<number | undefined> {
    return opfsBytes(Array.from({ length: SLOTS }, (_, slot) => `${this.file}.pool-${slot}`));
  }

  async io(): Promise<IoCount | undefined> {
    if (this.worker === undefined) return undefined;
    return (await this.call("io")) as IoCount;
  }

  async memory(): Promise<Memory | undefined> {
    if (this.worker === undefined) return undefined;
    return (await this.call("memory")) as Memory;
  }

  async destroy(): Promise<void> {
    await this.close();
    const root = await navigator.storage.getDirectory();
    for (let slot = 0; slot < SLOTS; slot += 1) {
      await root.removeEntry(`${this.file}.pool-${slot}`).catch(() => undefined);
    }
  }

  private call(op: string, ...args: unknown[]): Promise<unknown> {
    const worker = this.worker;
    if (worker === undefined) return Promise.reject(new Error("engine subject is not open"));
    const id = (this.next += 1);
    return new Promise((resolve, reject) => {
      this.pending.set(id, { resolve, reject });
      worker.postMessage({ id, op, args });
    });
  }
}
