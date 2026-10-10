import type { Dataset } from "./data";
import type { IoCount, Memory } from "./probe";
import { opfsBytes, type Subject } from "./subject";
import engineUrl from "./worker/engine.ts?worker&url";

const SLOTS = 12;

/** The log-structured engine with a store-native layout, driven from the page over its worker. */
export class EngineSubject implements Subject {
  readonly name = "lsm-engine";
  private worker: Worker | undefined;
  private next = 0;
  private issueKeys: string[] = [];
  private labelKeys: string[] = [];
  private readonly pending = new Map<
    number,
    { resolve: (value: unknown) => void; reject: (error: Error) => void }
  >();

  constructor(private readonly file: string) {}

  async open(): Promise<void> {
    const worker = new Worker(new URL(engineUrl, import.meta.url), { type: "module" });
    worker.addEventListener("message", (event: MessageEvent) => {
      const { id, result, error } = event.data as { id: number; result: unknown; error?: string };
      const waiter = this.pending.get(id);
      this.pending.delete(id);
      if (error === undefined) waiter?.resolve(result);
      else waiter?.reject(new Error(error));
    });
    this.worker = worker;
    await this.call("open", this.file);
  }

  async load(dataset: Dataset): Promise<void> {
    this.issueKeys = dataset.issues.map((issue) => issue.key);
    this.labelKeys = dataset.labels.map((label) => label.key);
    await this.call("load", dataset);
  }

  async hydrate(): Promise<number> {
    const bytes = (await this.call("hydrate")) as Uint8Array;
    const view = new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength);
    const decoder = new TextDecoder();
    const rows: unknown[] = [];
    for (let at = 0; at < bytes.length;) {
      const length = view.getUint32(at, true);
      rows.push(JSON.parse(decoder.decode(bytes.subarray(at + 4, at + 4 + length))));
      at += 4 + length;
    }
    return rows.length;
  }

  async list(team: string, state: string, limit: number): Promise<number> {
    return ((await this.call("list", team, state, limit)) as unknown[]).length;
  }

  async byLabel(label: number, limit: number): Promise<number> {
    return ((await this.call("byLabel", this.labelKeys[label], limit)) as unknown[]).length;
  }

  async get(position: number): Promise<void> {
    await this.call("get", this.issueKeys[position]);
  }

  async detail(position: number): Promise<void> {
    await this.call("detail", this.issueKeys[position]);
  }

  async update(position: number, priority: number, updatedAt: number): Promise<void> {
    await this.call("update", this.issueKeys[position], priority, updatedAt);
  }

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
