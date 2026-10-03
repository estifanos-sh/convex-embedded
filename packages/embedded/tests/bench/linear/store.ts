import type { GenericId } from "convex/values";

import type { Dataset } from "./data";
import type { IoCount } from "./probe";
import { opfsBytes, type Subject } from "./subject";
import storeWorkerUrl from "./worker/store.ts?worker&url";

/** Where the bench's production build is served; a variable, so the dev server leaves it alone. */
const SHIPPED_ENTRY: string = "/linear-shipped/shipped.js";

/** The files the store keeps beside its storage path: its engine's pool. */
const STORE_SUFFIXES = ["", ...Array.from({ length: 47 }, (_, at) => `-${at + 1}`)];

/** The client and the bench's functions, from one build of the application. */
type Kit = typeof import("./shipped");
type Client = InstanceType<Kit["ConvexEmbeddedClient"]>;

/**
 * The embedded store through its public client, on the page as an application uses it: its
 * production build (`shipped`), whose worker carries the IO probe in front of the package's worker
 * entry, or the dev server's module graph, whose worker is swapped for one that loads the probe.
 */
export class StoreSubject implements Subject {
  readonly name: string;
  private kit: Kit | undefined;
  private client: Client | undefined;
  private issueIds: GenericId<"issues">[] = [];
  private labelIds: GenericId<"labels">[] = [];
  private readonly NativeWorker = globalThis.Worker;
  private readonly workers = new Set<Worker>();

  constructor(
    private readonly storageId: string,
    private readonly shipped: boolean,
  ) {
    this.name = shipped ? "embedded" : "embedded-dev";
    const workers = this.workers;
    globalThis.Worker = class extends this.NativeWorker {
      constructor(url: string | URL, options?: WorkerOptions) {
        const at = String(url);
        const instrument = shipped
          ? at.includes("/linear-shipped/assets/store-")
          : at.includes("browser-embedded");
        super(instrument && !shipped ? new URL(storeWorkerUrl, import.meta.url) : url, options);
        if (instrument) workers.add(this);
      }

      override terminate(): void {
        workers.delete(this);
        super.terminate();
      }
    };
  }

  async open(): Promise<void> {
    localStorage.setItem("convex-embedded.storageId", this.storageId);
    const { ConvexEmbeddedClient } = (this.kit ??= this.shipped
      ? ((await import(/* @vite-ignore */ SHIPPED_ENTRY)) as Kit)
      : await import("./shipped"));
    const client = new ConvexEmbeddedClient();
    await client.open();
    this.client = client;
  }

  async load(dataset: Dataset, batch: number): Promise<void> {
    const client = this.opened();
    this.issueIds = [];
    for (let at = 0; at < dataset.issues.length; at += batch) {
      const ids = await client.mutation(this.functions().insertIssues, {
        rows: dataset.issues.slice(at, at + batch),
      });
      this.issueIds.push(...ids);
    }
    this.labelIds = await client.mutation(this.functions().insertLabels, {
      rows: [...dataset.labels],
    });
    const issues = this.issueIds;
    const labels = this.labelIds;
    for (let at = 0; at < dataset.issueLabels.length; at += batch) {
      const rows = dataset.issueLabels
        .slice(at, at + batch)
        .map((row) => ({ issue: issues[row.issue]!, label: labels[row.label]! }));
      await client.mutation(this.functions().insertIssueLabels, { rows });
    }
    for (let at = 0; at < dataset.comments.length; at += batch) {
      const rows = dataset.comments
        .slice(at, at + batch)
        .map((row) => ({ ...row, issue: issues[row.issue]! }));
      await client.mutation(this.functions().insertComments, { rows });
    }
  }

  async hydrate(): Promise<number> {
    const client = this.opened();
    let rows = 0;
    let cursor: string | null = null;
    for (;;) {
      const page: { page: unknown[]; isDone: boolean; continueCursor: string } = await client.query(
        this.functions().issuesPage,
        { cursor, numItems: 1000 },
      );
      rows += page.page.length;
      if (page.isDone) return rows;
      cursor = page.continueCursor;
    }
  }

  async list(team: string, state: string, limit: number): Promise<number> {
    return ((await this.opened().query(this.functions().list, { team, state, limit })) as unknown[])
      .length;
  }

  async byLabel(label: number, limit: number): Promise<number> {
    const rows = await this.opened().query(this.functions().byLabel, {
      label: this.labelIds[label]!,
      limit,
    });
    return (rows as unknown[]).length;
  }

  async get(position: number): Promise<void> {
    await this.opened().query(this.functions().get, { id: this.issueIds[position]! });
  }

  async detail(position: number): Promise<void> {
    await this.opened().query(this.functions().detail, { id: this.issueIds[position]! });
  }

  async update(position: number, priority: number, updatedAt: number): Promise<void> {
    await this.opened().mutation(this.functions().update, {
      id: this.issueIds[position]!,
      priority,
      updatedAt,
    });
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
    const counts = await Promise.all(
      [...this.workers].map(
        (worker) =>
          new Promise<IoCount>((resolve, reject) => {
            const timer = setTimeout(() => reject(new Error("store probe timed out")), 5_000);
            const receive = (event: MessageEvent): void => {
              if (event.data?.op !== "bench-probe") return;
              clearTimeout(timer);
              worker.removeEventListener("message", receive);
              resolve(event.data.count as IoCount);
            };
            worker.addEventListener("message", receive);
            worker.postMessage({ op: "bench-probe" });
          }),
      ),
    );
    if (counts.length === 0) return undefined;
    const total = { ...counts[0]! };
    for (const count of counts.slice(1)) {
      for (const key of Object.keys(total) as (keyof IoCount)[]) total[key] += count[key];
    }
    return total;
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

  private functions(): Kit {
    if (this.kit === undefined) throw new Error("embedded subject is not open");
    return this.kit;
  }

  private opened(): Client {
    if (this.client === undefined) throw new Error("embedded subject is not open");
    return this.client;
  }
}
