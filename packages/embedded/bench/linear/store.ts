import { makeFunctionReference } from "convex/server";
import type { GenericId } from "convex/values";

import type { ConvexEmbeddedClient } from "@estifanos-sh/convex-embedded/browser";

import { handle } from "../../src/runtime/handle";
import { LinearApp } from "./app";
import type { Batch, Dataset } from "./data";
import * as files from "./local/files";
import type { IoCount, Memory } from "./probe";
import { opfsBytes, type Certificate, type Durability, type Fields, type Subject } from "./subject";

/** The files the store keeps beside its storage path: its engine's pool. */
const STORE_SUFFIXES = ["", ...Array.from({ length: 47 }, (_, at) => `-${at + 1}`)];

/** Where the store's worker is, and what the subject puts in its place, if anything. */
export interface StoreWorker {
  /** A part of the URL only the store's worker has. */
  readonly marks: string;
  /** The worker to start instead, with the IO probe in front of the package's worker entry. */
  readonly swap?: URL;
}

/**
 * The embedded store through its public client, on the page as an application uses it: the race's
 * production build (`embedded`, or `embedded-heap` on the heap-counting module), whose worker
 * carries the IO probe in front of the package's worker entry, or the dev server's module graph
 * (`embedded-dev`), whose worker is swapped for one that loads the probe.
 */
export class StoreSubject implements Subject, Fields {
  readonly certificate: Certificate;
  readonly fields: Fields = this;
  private client: ConvexEmbeddedClient | undefined;
  private durability: Durability = "grouped";
  private readonly app = new LinearApp(() => {
    const client = this.opened();
    return {
      query: (reference, args) => client.query(reference as never, args as never),
      mutation: (reference, args) => client.mutation(reference as never, args as never),
    };
  });
  readonly decoder = this.app.decoder;
  private readonly NativeWorker = globalThis.Worker;
  private readonly workers = new Set<Worker>();
  /** The store's state as it opened: `ready` and whether durable. */
  storage = "unopened";

  constructor(
    readonly name: string,
    private readonly storageId: string,
    private readonly create: () => ConvexEmbeddedClient,
    worker: StoreWorker,
  ) {
    this.certificate = {
      role: name === "embedded" ? "product" : "diagnostic",
      thread: "worker",
      strict: null,
      fence: "client.flush() after each write; grouped: one client.flush()",
      rows: "Convex documents in the engine's binary codec, with the schema's indexes",
      build: worker.swap === undefined ? "production" : "dev",
    };
    const workers = this.workers;
    globalThis.Worker = class extends this.NativeWorker {
      constructor(url: string | URL, options?: WorkerOptions) {
        const instrument = String(url).includes(worker.marks);
        super(instrument && worker.swap !== undefined ? worker.swap : url, options);
        if (instrument) workers.add(this);
      }

      override terminate(): void {
        workers.delete(this);
        super.terminate();
      }
    };
  }

  /** Opens the client; a store that is not ready and durable aborts the race. */
  async open(durability: Durability = "grouped"): Promise<void> {
    this.durability = durability;
    localStorage.setItem("convex-embedded.storageId", this.storageId);
    const client = this.create();
    await client.open();
    this.client = client;
    const local = client[handle].connection.get().local;
    this.storage = JSON.stringify(local);
    if (local.status !== "ready" || !local.durable) {
      throw new Error(`the embedded store opened ${this.storage}, not ready and durable`);
    }
  }

  load(dataset: Dataset, batches: readonly Batch[]): Promise<void> {
    return this.app.load(dataset, batches);
  }

  hydrate(): Promise<unknown> {
    return this.app.hydrate();
  }

  list(team: string, state: string, limit: number): Promise<unknown> {
    return this.app.list(team, state, limit);
  }

  byLabel(label: number, limit: number): Promise<unknown> {
    return this.app.byLabel(label, limit);
  }

  get(position: number): Promise<unknown> {
    return this.app.get(position);
  }

  detail(position: number): Promise<unknown> {
    return this.app.detail(position);
  }

  assigned(assignee: string, limit: number): Promise<unknown> {
    return this.app.assigned(assignee, limit);
  }

  async update(position: number, priority: number, updatedAt: number): Promise<void> {
    await this.app.update(position, priority, updatedAt);
    if (this.durability === "strict") await this.opened().flush();
  }

  mutation(
    name: "notes:create" | "notes:type" | "notes:append" | "cards:seed",
    args: Record<string, string | number>,
  ): Promise<unknown> {
    return this.opened().mutation(makeFunctionReference<"mutation">(name), args);
  }

  query(name: "cards:page", args: Record<string, string | number>): Promise<unknown> {
    return this.opened().query(makeFunctionReference<"query">(name), args);
  }

  async fileStore(bytes: number): Promise<GenericId<"_storage">> {
    return await this.opened().action(files.fileStore, { bytes });
  }

  fileGet(id: GenericId<"_storage">, reads: number): Promise<unknown> {
    return this.opened().action(files.fileGet, { id, reads });
  }

  fileUrl(id: GenericId<"_storage">): Promise<unknown> {
    return this.opened().action(files.fileUrl, { id });
  }

  fence(): Promise<void> {
    return this.opened().flush();
  }

  async close(): Promise<void> {
    await this.client?.close();
    this.client = undefined;
    // A closed client's worker ends itself without `terminate`, and answers no probe.
    this.workers.clear();
  }

  size(): Promise<number | undefined> {
    return opfsBytes(
      STORE_SUFFIXES.map((suffix) => `convex-embedded-${this.storageId}.db${suffix}`),
    );
  }

  async io(): Promise<IoCount | undefined> {
    const counts = await this.probe<IoCount>("bench-probe", "count");
    if (counts.length === 0) return undefined;
    const total = { ...counts[0]! };
    for (const count of counts.slice(1)) {
      for (const key of Object.keys(total) as (keyof IoCount)[]) total[key] += count[key];
    }
    return total;
  }

  async memory(): Promise<Memory | undefined> {
    const read = await this.probe<Memory>("bench-memory", "memory");
    if (read.length === 0) return undefined;
    const sum = (values: (number | undefined)[]): number | undefined =>
      values.every((value) => value === undefined)
        ? undefined
        : values.reduce<number>((total, value) => total + (value ?? 0), 0);
    const heaps = read.flatMap((memory) => (memory.heap === undefined ? [] : [memory.heap]));
    return {
      wasmBytes: sum(read.map((memory) => memory.wasmBytes)),
      heap:
        heaps.length === 0
          ? undefined
          : {
              allocated: sum(heaps.map((heap) => heap.allocated)) ?? 0,
              blocks: sum(heaps.map((heap) => heap.blocks)) ?? 0,
              live: sum(heaps.map((heap) => heap.live)) ?? 0,
              peak: sum(heaps.map((heap) => heap.peak)) ?? 0,
            },
    };
  }

  /** Each instrumented worker's answer to one probe request, read off its `field`. */
  private probe<T>(op: string, field: string): Promise<T[]> {
    return Promise.all(
      [...this.workers].map(
        (worker) =>
          new Promise<T>((resolve, reject) => {
            const timer = setTimeout(() => reject(new Error("store probe timed out")), 5_000);
            const receive = (event: MessageEvent): void => {
              if (event.data?.op !== op) return;
              clearTimeout(timer);
              worker.removeEventListener("message", receive);
              resolve(event.data[field] as T);
            };
            worker.addEventListener("message", receive);
            worker.postMessage({ op });
          }),
      ),
    );
  }

  async destroy(): Promise<void> {
    await this.close();
    globalThis.Worker = this.NativeWorker;
    const root = await navigator.storage.getDirectory();
    for (const suffix of STORE_SUFFIXES) {
      await root
        .removeEntry(`convex-embedded-${this.storageId}.db${suffix}`)
        .catch(() => undefined);
    }
  }

  private opened(): ConvexEmbeddedClient {
    if (this.client === undefined) throw new Error("embedded subject is not open");
    return this.client;
  }
}
