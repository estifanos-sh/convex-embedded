import type { Batch, Dataset } from "./data";
import { RowDecoder } from "./oracle";
import type { IoCount, Memory } from "./probe";
import { opfsBytes, type Subject } from "./subject";
import handUrl from "./worker/hand.ts?worker&url";

/**
 * The hand-coded workload oracle (`worker/hand.ts`), driven from the page over its worker: what
 * moving the bytes costs with nothing general in the way. It is shown beside the stores, never
 * ranked, and takes no part in the write, durability, footprint or winner tables.
 */
export class HandSubject implements Subject {
  readonly name = "hand-oracle";
  readonly certificate = {
    role: "oracle",
    thread: "worker",
    strict: "its index is written only at a fence or close",
    fence: "index write and a sync of every file",
    rows: "length-prefixed JSON rows and an in-memory index",
    build: "production",
  } as const;
  /** A comment names its issue by the issue's position. */
  readonly decoder = new RowDecoder((issue) => this.keys[Number(issue)] ?? String(issue));
  private keys: readonly string[] = [];
  private worker: Worker | undefined;
  private next = 0;
  private readonly pending = new Map<
    number,
    { resolve: (value: unknown) => void; reject: (error: Error) => void }
  >();

  constructor(private readonly file: string) {}

  async open(): Promise<void> {
    const worker = new Worker(new URL(handUrl, import.meta.url), { type: "module" });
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

  /** Writes each table whole: the oracle keeps no transactions, so `batches` bound nothing. */
  async load(dataset: Dataset, _batches: readonly Batch[]): Promise<void> {
    this.keyed(dataset);
    await this.call("load", dataset);
  }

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

  async fence(): Promise<void> {
    await this.call("fence");
  }

  async update(position: number, priority: number, updatedAt: number): Promise<void> {
    await this.call("update", position, priority, updatedAt);
  }

  async close(): Promise<void> {
    if (this.worker === undefined) return;
    await this.call("close");
    this.worker.terminate();
    this.worker = undefined;
  }

  size(): Promise<number | undefined> {
    return opfsBytes(
      ["issues", "labels", "comments", "index"].map((file) => `${this.file}.${file}`),
    );
  }

  async io(): Promise<IoCount | undefined> {
    if (this.worker === undefined) return undefined;
    return (await this.call("io")) as IoCount;
  }

  async memory(): Promise<Memory | undefined> {
    return undefined;
  }

  async destroy(): Promise<void> {
    await this.close();
    const root = await navigator.storage.getDirectory();
    for (const file of ["issues", "labels", "comments", "index"]) {
      await root.removeEntry(`${this.file}.${file}`).catch(() => undefined);
    }
  }

  private call(op: string, ...args: unknown[]): Promise<unknown> {
    const worker = this.worker;
    if (worker === undefined) return Promise.reject(new Error("hand-coded oracle is not open"));
    const id = (this.next += 1);
    return new Promise((resolve, reject) => {
      this.pending.set(id, { resolve, reject });
      worker.postMessage({ id, op, args });
    });
  }
}
