import type { GenericId } from "convex/values";

import type { Dataset } from "./data";
import {
  byLabel,
  detail,
  get,
  insertComments,
  insertIssueLabels,
  insertIssues,
  insertLabels,
  issuesPage,
  list,
  update,
} from "./local/linear";
import type { IoCount } from "./probe";
import { opfsBytes, type Subject } from "./subject";
import storeWorkerUrl from "./worker/store.ts?worker&url";

/** The files the store keeps beside its storage path: its engine's pool. */
const STORE_SUFFIXES = ["", ...Array.from({ length: 15 }, (_, at) => `-${at + 1}`)];

type Client = InstanceType<
  (typeof import("@estifanos-sh/convex-embedded/browser"))["ConvexEmbeddedClient"]
>;

/**
 * The embedded store through its public client, on the page as an application uses it. The
 * client's worker is swapped for one that loads the IO probe before the package's worker entry.
 */
export class StoreSubject implements Subject {
  readonly name = "embedded";
  private client: Client | undefined;
  private issueIds: GenericId<"issues">[] = [];
  private labelIds: GenericId<"labels">[] = [];
  private readonly NativeWorker = globalThis.Worker;
  private readonly workers = new Set<Worker>();

  constructor(private readonly storageId: string) {
    const workers = this.workers;
    globalThis.Worker = class extends this.NativeWorker {
      constructor(url: string | URL, options?: WorkerOptions) {
        const instrument = String(url).includes("browser-embedded");
        super(instrument ? new URL(storeWorkerUrl, import.meta.url) : url, options);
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
    const { ConvexEmbeddedClient } = await import("@estifanos-sh/convex-embedded/browser");
    const client = new ConvexEmbeddedClient();
    await client.open();
    this.client = client;
  }

  async load(dataset: Dataset, batch: number): Promise<void> {
    const client = this.opened();
    this.issueIds = [];
    for (let at = 0; at < dataset.issues.length; at += batch) {
      const ids = await client.mutation(insertIssues, {
        rows: dataset.issues.slice(at, at + batch),
      });
      this.issueIds.push(...ids);
    }
    this.labelIds = await client.mutation(insertLabels, { rows: [...dataset.labels] });
    const issues = this.issueIds;
    const labels = this.labelIds;
    for (let at = 0; at < dataset.issueLabels.length; at += batch) {
      const rows = dataset.issueLabels
        .slice(at, at + batch)
        .map((row) => ({ issue: issues[row.issue]!, label: labels[row.label]! }));
      await client.mutation(insertIssueLabels, { rows });
    }
    for (let at = 0; at < dataset.comments.length; at += batch) {
      const rows = dataset.comments
        .slice(at, at + batch)
        .map((row) => ({ ...row, issue: issues[row.issue]! }));
      await client.mutation(insertComments, { rows });
    }
  }

  async hydrate(): Promise<number> {
    const client = this.opened();
    let rows = 0;
    let cursor: string | null = null;
    for (;;) {
      const page: { page: unknown[]; isDone: boolean; continueCursor: string } = await client.query(
        issuesPage,
        { cursor, numItems: 1000 },
      );
      rows += page.page.length;
      if (page.isDone) return rows;
      cursor = page.continueCursor;
    }
  }

  async list(team: string, state: string, limit: number): Promise<number> {
    return ((await this.opened().query(list, { team, state, limit })) as unknown[]).length;
  }

  async byLabel(label: number, limit: number): Promise<number> {
    const rows = await this.opened().query(byLabel, {
      label: this.labelIds[label]!,
      limit,
    });
    return (rows as unknown[]).length;
  }

  async get(position: number): Promise<void> {
    await this.opened().query(get, { id: this.issueIds[position]! });
  }

  async detail(position: number): Promise<void> {
    await this.opened().query(detail, { id: this.issueIds[position]! });
  }

  async update(position: number, priority: number, updatedAt: number): Promise<void> {
    await this.opened().mutation(update, {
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

  private opened(): Client {
    if (this.client === undefined) throw new Error("embedded subject is not open");
    return this.client;
  }
}
