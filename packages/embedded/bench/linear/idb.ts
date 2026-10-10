import type { Dataset } from "./data";
import type { IoCount, Memory } from "./probe";
import type { Subject } from "./subject";

type Durability = "default" | "strict" | "relaxed";

/**
 * Raw IndexedDB as an application would lay the dataset out: one object store per table keyed by
 * the row's key, the list and relation indexes the workloads read, batched `getAll` reads, and one
 * transaction per write. It runs on the page, where an application would call it.
 */
export class IdbSubject implements Subject {
  readonly name: string;
  private db: IDBDatabase | undefined;
  private issueKeys: string[] = [];
  private labelKeys: string[] = [];

  constructor(
    private readonly database: string,
    private readonly durability: Durability,
  ) {
    this.name = durability === "default" ? "indexeddb" : `indexeddb-${durability}`;
  }

  async open(): Promise<void> {
    this.db = await new Promise<IDBDatabase>((resolve, reject) => {
      const request = indexedDB.open(this.database, 1);
      request.onupgradeneeded = () => {
        const db = request.result;
        const issues = db.createObjectStore("issues", { keyPath: "key" });
        issues.createIndex("by_team_state", ["team", "state", "sortOrder"]);
        issues.createIndex("by_assignee", ["assignee", "updatedAt"]);
        db.createObjectStore("labels", { keyPath: "key" });
        const links = db.createObjectStore("issueLabels", { keyPath: ["issue", "label"] });
        links.createIndex("by_label", "label");
        links.createIndex("by_issue", "issue");
        const comments = db.createObjectStore("comments", { autoIncrement: true });
        comments.createIndex("by_issue", ["issue", "createdAt"]);
      };
      request.onsuccess = () => resolve(request.result);
      request.onerror = () => reject(request.error);
    });
  }

  async load(dataset: Dataset, batch: number): Promise<void> {
    this.keys(dataset);
    const issues = this.issueKeys;
    const labels = this.labelKeys;
    await this.batches("issues", dataset.issues, batch, (row) => row);
    await this.batches("labels", dataset.labels, batch, (row) => row);
    await this.batches("issueLabels", dataset.issueLabels, batch, (row) => ({
      issue: issues[row.issue],
      label: labels[row.label],
    }));
    await this.batches("comments", dataset.comments, batch, (row) => ({
      ...row,
      issue: issues[row.issue],
    }));
  }

  /** The keys the dataset gives its rows, so a reopened subject can address them. */
  keys(dataset: Dataset): void {
    this.issueKeys = dataset.issues.map((issue) => issue.key);
    this.labelKeys = dataset.labels.map((label) => label.key);
  }

  async hydrate(): Promise<number> {
    let rows = 0;
    let after: IDBValidKey | undefined;
    for (;;) {
      const range = after === undefined ? undefined : IDBKeyRange.lowerBound(after, true);
      const page = await this.request<{ key: string }[]>(
        this.store("issues", "readonly").getAll(range, 1000),
      );
      rows += page.length;
      if (page.length < 1000) return rows;
      after = page[page.length - 1]!.key;
    }
  }

  async list(team: string, state: string, limit: number): Promise<number> {
    const range = IDBKeyRange.bound([team, state, -Infinity], [team, state, Infinity]);
    const rows = await this.request<unknown[]>(
      this.store("issues", "readonly").index("by_team_state").getAll(range, limit),
    );
    return rows.length;
  }

  async byLabel(label: number, limit: number): Promise<number> {
    const transaction = this.transaction(["issueLabels", "issues"], "readonly");
    const links = await this.request<{ issue: string }[]>(
      transaction.objectStore("issueLabels").index("by_label").getAll(this.labelKeys[label], limit),
    );
    const issues = transaction.objectStore("issues");
    const rows = await Promise.all(links.map((link) => this.request(issues.get(link.issue))));
    return rows.length;
  }

  async get(position: number): Promise<void> {
    await this.request(this.store("issues", "readonly").get(this.issueKeys[position]!));
  }

  async detail(position: number): Promise<void> {
    const key = this.issueKeys[position]!;
    const transaction = this.transaction(
      ["issues", "issueLabels", "labels", "comments"],
      "readonly",
    );
    const [, links] = await Promise.all([
      this.request(transaction.objectStore("issues").get(key)),
      this.request<{ label: string }[]>(
        transaction.objectStore("issueLabels").index("by_issue").getAll(key),
      ),
      this.request(
        transaction
          .objectStore("comments")
          .index("by_issue")
          .getAll(IDBKeyRange.bound([key, -Infinity], [key, Infinity])),
      ),
    ]);
    const labels = transaction.objectStore("labels");
    await Promise.all(links.map((link) => this.request(labels.get(link.label))));
  }

  async update(position: number, priority: number, updatedAt: number): Promise<void> {
    const transaction = this.transaction(["issues"], "readwrite");
    const issues = transaction.objectStore("issues");
    const row = await this.request<Record<string, unknown>>(issues.get(this.issueKeys[position]!));
    issues.put({ ...row, priority, updatedAt });
    await this.done(transaction);
  }

  async close(): Promise<void> {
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

  private async batches<Row>(
    name: string,
    rows: readonly Row[],
    batch: number,
    shape: (row: Row) => unknown,
  ): Promise<void> {
    for (let at = 0; at < rows.length; at += batch) {
      const transaction = this.transaction([name], "readwrite");
      const store = transaction.objectStore(name);
      for (const row of rows.slice(at, at + batch)) store.add(shape(row));
      await this.done(transaction);
    }
  }

  private transaction(names: string[], mode: IDBTransactionMode): IDBTransaction {
    if (this.db === undefined) throw new Error("IndexedDB subject is not open");
    return this.durability === "default"
      ? this.db.transaction(names, mode)
      : this.db.transaction(names, mode, { durability: this.durability });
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
