import type { Batch, Dataset } from "./data";
import { RowDecoder } from "./oracle";
import type { IoCount, Memory } from "./probe";
import type { Durability, Subject } from "./subject";

/**
 * Raw IndexedDB as an application would lay the dataset out: one object store per table keyed by
 * the row's position (as Turso keys a row by its integer id), the list and relation indexes the
 * workloads read with the position last so ties keep creation order, batched `getAll` reads, and
 * one transaction per write. It runs on the page, where an application calls it. Strict writes
 * commit with `durability: "strict"`, which the browser completes only once the write is flushed;
 * grouped ones `relaxed`, and the run ends with one strict transaction, which flushes them too.
 */
export class IdbSubject implements Subject {
  readonly name = "indexeddb";
  readonly certificate = {
    role: "product",
    thread: "main",
    strict: null,
    fence: 'readwrite transaction with durability "strict"; grouped: one strict transaction',
    rows: "structured-clone records in the browser's IndexedDB backend",
    build: "production",
  } as const;
  /** A comment names its issue by the issue's position. */
  readonly decoder = new RowDecoder((issue) => this.keys[Number(issue)] ?? String(issue));
  private db: IDBDatabase | undefined;
  private durability: IDBTransactionDurability = "relaxed";
  private keys: readonly string[] = [];

  constructor(private readonly database: string) {}

  async open(durability: Durability = "grouped"): Promise<void> {
    this.durability = durability === "strict" ? "strict" : "relaxed";
    this.db = await new Promise<IDBDatabase>((resolve, reject) => {
      const request = indexedDB.open(this.database, 1);
      request.onupgradeneeded = () => {
        const db = request.result;
        const issues = db.createObjectStore("issues", { keyPath: "at" });
        issues.createIndex("by_team_state", ["team", "state", "sortOrder", "at"]);
        issues.createIndex("by_assignee", ["assignee", "updatedAt", "at"]);
        db.createObjectStore("labels", { keyPath: "at" });
        const links = db.createObjectStore("issueLabels", { keyPath: "at" });
        links.createIndex("by_label", ["label", "at"]);
        links.createIndex("by_issue", ["issue", "at"]);
        const comments = db.createObjectStore("comments", { keyPath: "at" });
        comments.createIndex("by_issue", ["issue", "createdAt", "at"]);
        db.createObjectStore("fence");
      };
      request.onsuccess = () => resolve(request.result);
      request.onerror = () => reject(request.error);
    });
  }

  async load(dataset: Dataset, batches: readonly Batch[]): Promise<void> {
    this.keyed(dataset);
    for (const { table, from, to } of batches) {
      const transaction = this.transaction([table], "readwrite");
      const store = transaction.objectStore(table);
      for (let at = from; at < to; at += 1) store.add({ ...dataset[table][at]!, at });
      await this.done(transaction);
    }
  }

  /** The keys the dataset gives its rows, so a reopened subject names a comment's issue. */
  keyed(dataset: Dataset): void {
    this.keys = dataset.issues.map((issue) => issue.key);
  }

  async hydrate(): Promise<unknown> {
    const rows: { at: number }[] = [];
    for (;;) {
      const after = rows.at(-1)?.at;
      const range = after === undefined ? undefined : IDBKeyRange.lowerBound(after, true);
      const page = await this.request<{ at: number }[]>(
        this.store("issues", "readonly").getAll(range, 1000),
      );
      rows.push(...page);
      if (page.length < 1000) return rows;
    }
  }

  list(team: string, state: string, limit: number): Promise<unknown> {
    const range = IDBKeyRange.bound(
      [team, state, -Infinity, -Infinity],
      [team, state, Infinity, Infinity],
    );
    return this.request(
      this.store("issues", "readonly").index("by_team_state").getAll(range, limit),
    );
  }

  async byLabel(label: number, limit: number): Promise<unknown> {
    const transaction = this.transaction(["issueLabels", "issues"], "readonly");
    const links = await this.request<{ issue: number }[]>(
      transaction
        .objectStore("issueLabels")
        .index("by_label")
        .getAll(IDBKeyRange.bound([label, -Infinity], [label, Infinity]), limit),
    );
    const issues = transaction.objectStore("issues");
    return Promise.all(links.map((link) => this.request(issues.get(link.issue))));
  }

  get(position: number): Promise<unknown> {
    return this.request(this.store("issues", "readonly").get(position));
  }

  async detail(position: number): Promise<unknown> {
    const transaction = this.transaction(
      ["issues", "issueLabels", "labels", "comments"],
      "readonly",
    );
    const [issue, links, comments] = await Promise.all([
      this.request(transaction.objectStore("issues").get(position)),
      this.request<{ label: number }[]>(
        transaction
          .objectStore("issueLabels")
          .index("by_issue")
          .getAll(IDBKeyRange.bound([position, -Infinity], [position, Infinity])),
      ),
      this.request<unknown[]>(
        transaction
          .objectStore("comments")
          .index("by_issue")
          .getAll(
            IDBKeyRange.bound([position, -Infinity, -Infinity], [position, Infinity, Infinity]),
          ),
      ),
    ]);
    const store = transaction.objectStore("labels");
    const labels = await Promise.all(links.map((link) => this.request(store.get(link.label))));
    return { issue, labels, comments };
  }

  assigned(assignee: string, limit: number): Promise<unknown> {
    const range = IDBKeyRange.bound(
      [assignee, -Infinity, -Infinity],
      [assignee, Infinity, Infinity],
    );
    return this.request(this.store("issues", "readonly").index("by_assignee").getAll(range, limit));
  }

  async update(position: number, priority: number, updatedAt: number): Promise<void> {
    const transaction = this.transaction(["issues"], "readwrite");
    const issues = transaction.objectStore("issues");
    const row = await this.request<Record<string, unknown>>(issues.get(position));
    issues.put({ ...row, priority, updatedAt });
    await this.done(transaction);
  }

  /** One strict transaction, which the browser completes only once everything before it is flushed. */
  async fence(): Promise<void> {
    if (this.db === undefined) throw new Error("IndexedDB subject is not open");
    const transaction = this.db.transaction(["fence"], "readwrite", { durability: "strict" });
    transaction.objectStore("fence").put(Date.now(), "fence");
    await this.done(transaction);
  }

  async close(): Promise<void> {
    if (this.db !== undefined) await this.fence();
    this.db?.close();
    this.db = undefined;
  }

  async size(): Promise<number | undefined> {
    return undefined;
  }

  async io(): Promise<IoCount | undefined> {
    return undefined;
  }

  async memory(): Promise<Memory | undefined> {
    return undefined;
  }

  async destroy(): Promise<void> {
    await this.close();
    await new Promise<void>((resolve, reject) => {
      const request = indexedDB.deleteDatabase(this.database);
      request.onsuccess = () => resolve();
      request.onerror = () => reject(request.error);
    });
  }

  private transaction(names: string[], mode: IDBTransactionMode): IDBTransaction {
    if (this.db === undefined) throw new Error("IndexedDB subject is not open");
    return this.db.transaction(names, mode, { durability: this.durability });
  }

  private store(name: string, mode: IDBTransactionMode): IDBObjectStore {
    return this.transaction([name], mode).objectStore(name);
  }

  private request<T = unknown>(request: IDBRequest): Promise<T> {
    return new Promise((resolve, reject) => {
      request.onsuccess = () => resolve(request.result as T);
      request.onerror = () => reject(request.error);
    });
  }

  private done(transaction: IDBTransaction): Promise<void> {
    return new Promise((resolve, reject) => {
      transaction.oncomplete = () => resolve();
      transaction.onerror = () => reject(transaction.error);
      transaction.onabort = () => reject(transaction.error);
    });
  }
}
