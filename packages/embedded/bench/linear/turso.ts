import { connect, type Database } from "@tursodatabase/database-wasm/vite";

import type { Dataset } from "./data";
import type { IoCount, Memory } from "./probe";
import { opfsBytes, type Subject } from "./subject";

type Statement = Awaited<ReturnType<Database["prepare"]>>;

/**
 * Turso's published browser build, holding the dataset in the tables and indexes the embedded
 * store's schema declares (`convex/schema.ts`), with a row's position as its integer id, as a
 * store addresses a row by its `_id`. It runs on the page; Turso does its OPFS IO in its own worker.
 */
export class TursoSubject implements Subject {
  readonly name = "turso";
  private db: Database | undefined;
  private statements = new Map<string, Statement>();

  static readonly SCHEMA = [
    `CREATE TABLE IF NOT EXISTS issues (id INTEGER PRIMARY KEY, key TEXT NOT NULL, team TEXT NOT NULL,
      state TEXT NOT NULL, assignee TEXT NOT NULL, priority REAL NOT NULL, sort_order REAL NOT NULL,
      title TEXT NOT NULL, description TEXT NOT NULL, created_at REAL NOT NULL,
      updated_at REAL NOT NULL)`,
    "CREATE INDEX IF NOT EXISTS issues_by_team_state ON issues (team, state, sort_order)",
    "CREATE INDEX IF NOT EXISTS issues_by_assignee ON issues (assignee, updated_at)",
    `CREATE TABLE IF NOT EXISTS labels (id INTEGER PRIMARY KEY, key TEXT NOT NULL, name TEXT NOT NULL,
      color TEXT NOT NULL)`,
    `CREATE TABLE IF NOT EXISTS issue_labels (id INTEGER PRIMARY KEY, issue INTEGER NOT NULL,
      label INTEGER NOT NULL)`,
    "CREATE INDEX IF NOT EXISTS issue_labels_by_label ON issue_labels (label)",
    "CREATE INDEX IF NOT EXISTS issue_labels_by_issue ON issue_labels (issue)",
    `CREATE TABLE IF NOT EXISTS comments (id INTEGER PRIMARY KEY, issue INTEGER NOT NULL,
      author TEXT NOT NULL, body TEXT NOT NULL, created_at REAL NOT NULL)`,
    "CREATE INDEX IF NOT EXISTS comments_by_issue ON comments (issue, created_at)",
  ];
  static readonly PAGE = 1000;

  constructor(private readonly file: string) {}

  async open(): Promise<void> {
    const db = await connect(this.file);
    for (const statement of TursoSubject.SCHEMA) await db.exec(statement);
    this.db = db;
  }

  async load(dataset: Dataset, batch: number): Promise<void> {
    const issues = await this.statement(
      "INSERT INTO issues VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
    );
    await this.batches(dataset.issues, batch, (row, id) =>
      issues.run(
        id,
        row.key,
        row.team,
        row.state,
        row.assignee,
        row.priority,
        row.sortOrder,
        row.title,
        row.description,
        row.createdAt,
        row.updatedAt,
      ),
    );
    const labels = await this.statement("INSERT INTO labels VALUES (?, ?, ?, ?)");
    await this.batches(dataset.labels, batch, (row, id) =>
      labels.run(id, row.key, row.name, row.color),
    );
    const links = await this.statement("INSERT INTO issue_labels VALUES (?, ?, ?)");
    await this.batches(dataset.issueLabels, batch, (row, id) =>
      links.run(id, row.issue + 1, row.label + 1),
    );
    const comments = await this.statement("INSERT INTO comments VALUES (?, ?, ?, ?, ?)");
    await this.batches(dataset.comments, batch, (row, id) =>
      comments.run(id, row.issue + 1, row.author, row.body, row.createdAt),
    );
  }

  async hydrate(): Promise<number> {
    const page = await this.statement("SELECT * FROM issues WHERE id > ? ORDER BY id LIMIT ?");
    let rows = 0;
    for (;;) {
      const read = (await page.all(rows, TursoSubject.PAGE)) as unknown[];
      rows += read.length;
      if (read.length < TursoSubject.PAGE) return rows;
    }
  }

  async list(team: string, state: string, limit: number): Promise<number> {
    const list = await this.statement(
      "SELECT * FROM issues WHERE team = ? AND state = ? ORDER BY sort_order LIMIT ?",
    );
    return ((await list.all(team, state, limit)) as unknown[]).length;
  }

  async byLabel(label: number, limit: number): Promise<number> {
    const filter = await this.statement(
      "SELECT issues.* FROM issue_labels JOIN issues ON issues.id = issue_labels.issue " +
        "WHERE issue_labels.label = ? LIMIT ?",
    );
    return ((await filter.all(label + 1, limit)) as unknown[]).length;
  }

  async get(position: number): Promise<void> {
    await (await this.statement("SELECT * FROM issues WHERE id = ?")).get(position + 1);
  }

  async detail(position: number): Promise<void> {
    const id = position + 1;
    await (await this.statement("SELECT * FROM issues WHERE id = ?")).get(id);
    await (
      await this.statement(
        "SELECT labels.* FROM issue_labels JOIN labels ON labels.id = issue_labels.label " +
          "WHERE issue_labels.issue = ?",
      )
    ).all(id);
    await (
      await this.statement("SELECT * FROM comments WHERE issue = ? ORDER BY created_at")
    ).all(id);
  }

  async update(position: number, priority: number, updatedAt: number): Promise<void> {
    const update = await this.statement(
      "UPDATE issues SET priority = ?, updated_at = ? WHERE id = ?",
    );
    await update.run(priority, updatedAt, position + 1);
  }

  async close(): Promise<void> {
    for (const statement of this.statements.values()) statement.close();
    this.statements.clear();
    await this.db?.close();
    this.db = undefined;
  }

  size(): Promise<number | undefined> {
    return opfsBytes([this.file, `${this.file}-wal`]);
  }

  async io(): Promise<IoCount | undefined> {
    return undefined;
  }

  async memory(): Promise<Memory | undefined> {
    return undefined;
  }

  async destroy(): Promise<void> {
    await this.close();
    const root = await navigator.storage.getDirectory();
    for (const name of [this.file, `${this.file}-wal`]) {
      await root.removeEntry(name).catch(() => undefined);
    }
  }

  private async statement(sql: string): Promise<Statement> {
    const db = this.db;
    if (db === undefined) throw new Error("Turso subject is not open");
    const cached = this.statements.get(sql);
    if (cached !== undefined) return cached;
    const prepared = await db.prepare(sql);
    this.statements.set(sql, prepared);
    return prepared;
  }

  /** Insert `rows` a transaction of `batch` at a time; a row's id is its position plus one. */
  private async batches<Row>(
    rows: readonly Row[],
    batch: number,
    insert: (row: Row, id: number) => Promise<unknown>,
  ): Promise<void> {
    const db = this.db;
    if (db === undefined) throw new Error("Turso subject is not open");
    for (let at = 0; at < rows.length; at += batch) {
      await db.exec("BEGIN");
      for (const [offset, row] of rows.slice(at, at + batch).entries()) {
        await insert(row, at + offset + 1);
      }
      await db.exec("COMMIT");
    }
  }
}
