import { connect, type Database } from "@tursodatabase/database-wasm";

import type { Batch, Dataset } from "./data";
import { RowDecoder } from "./oracle";
import type { IoCount, Memory } from "./probe";
import { opfsBytes, type Durability, type Subject } from "./subject";

type Statement = Awaited<ReturnType<Database["prepare"]>>;

/**
 * Turso's published browser build, holding the dataset in the tables and indexes the embedded
 * store's schema declares (`convex/schema.ts`), with a row's position as its integer id, as a
 * store addresses a row by its `_id`. Its SQL engine runs on the page's main thread; Turso does
 * only its OPFS IO in its own worker. Strict writes run `PRAGMA synchronous = FULL`, read back, so a
 * commit returns once its WAL frames are synced; grouped ones `NORMAL`, which syncs only at a
 * checkpoint (its `OFF` loads 20,000 issues some 70 times slower), and the run ends with a FULL
 * checkpoint, which syncs the log and the database.
 */
export class TursoSubject implements Subject {
  readonly name = "turso";
  readonly certificate = {
    role: "product",
    thread: "main",
    strict: null,
    fence:
      "PRAGMA synchronous = FULL (WAL sync per commit); grouped: NORMAL, then " +
      "wal_checkpoint(TRUNCATE) under FULL",
    rows: "SQL rows (B-tree tables and indexes)",
    build: "production",
  } as const;
  /** A comment names its issue by the issue's integer id, its position plus one. */
  readonly decoder = new RowDecoder((issue) => this.keys[Number(issue) - 1] ?? String(issue));
  private db: Database | undefined;
  private statements = new Map<string, Statement>();
  private keys: readonly string[] = [];
  /** The sync mode it opened in, which the race records. */
  storage = "unopened";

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
  static readonly ISSUE =
    "issues.id AS id, key, team, state, assignee, priority, sort_order AS sortOrder, title, " +
    "description, created_at AS createdAt, updated_at AS updatedAt";

  constructor(private readonly file: string) {}

  async open(durability: Durability = "grouped"): Promise<void> {
    const db = await connect(this.file);
    for (const statement of TursoSubject.SCHEMA) await db.exec(statement);
    this.db = db;
    await this.synchronous(durability === "strict" ? "FULL" : "NORMAL");
    this.storage = `synchronous ${await this.level()}`;
  }

  /** Sets the sync mode and reads it back, refusing a build that ignores it. */
  private async synchronous(mode: "FULL" | "NORMAL"): Promise<void> {
    await this.opened().exec(`PRAGMA synchronous = ${mode}`);
    const level = await this.level();
    if (level !== (mode === "FULL" ? 2 : 1)) {
      throw new Error(`Turso answered synchronous ${level} after setting ${mode}`);
    }
  }

  private async level(): Promise<number> {
    const statement = await this.opened().prepare("PRAGMA synchronous");
    const read = (await statement.get()) as Record<string, unknown>;
    statement.close();
    return Number(Object.values(read)[0]);
  }

  async load(dataset: Dataset, batches: readonly Batch[]): Promise<void> {
    this.keys = dataset.issues.map((issue) => issue.key);
    const statements = {
      issues: await this.statement("INSERT INTO issues VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)"),
      labels: await this.statement("INSERT INTO labels VALUES (?, ?, ?, ?)"),
      issueLabels: await this.statement("INSERT INTO issue_labels VALUES (?, ?, ?)"),
      comments: await this.statement("INSERT INTO comments VALUES (?, ?, ?, ?, ?)"),
    };
    const db = this.opened();
    for (const { table, from, to } of batches) {
      await db.exec("BEGIN");
      for (let at = from; at < to; at += 1) {
        const id = at + 1;
        if (table === "issues") {
          const row = dataset.issues[at]!;
          await statements.issues.run(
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
          );
        } else if (table === "labels") {
          const row = dataset.labels[at]!;
          await statements.labels.run(id, row.key, row.name, row.color);
        } else if (table === "issueLabels") {
          const row = dataset.issueLabels[at]!;
          await statements.issueLabels.run(id, row.issue + 1, row.label + 1);
        } else {
          const row = dataset.comments[at]!;
          await statements.comments.run(id, row.issue + 1, row.author, row.body, row.createdAt);
        }
      }
      await db.exec("COMMIT");
    }
  }

  /** The keys the dataset gives its rows, so a reopened subject names a comment's issue. */
  keyed(dataset: Dataset): void {
    this.keys = dataset.issues.map((issue) => issue.key);
  }

  async hydrate(): Promise<unknown> {
    const page = await this.statement(
      `SELECT ${TursoSubject.ISSUE} FROM issues WHERE id > ? ORDER BY id LIMIT ?`,
    );
    const rows: { id: number }[] = [];
    for (;;) {
      const read = (await page.all(rows.at(-1)?.id ?? 0, TursoSubject.PAGE)) as { id: number }[];
      rows.push(...read);
      if (read.length < TursoSubject.PAGE) return rows;
    }
  }

  async list(team: string, state: string, limit: number): Promise<unknown> {
    const list = await this.statement(
      `SELECT ${TursoSubject.ISSUE} FROM issues WHERE team = ? AND state = ? ` +
        "ORDER BY sort_order, id LIMIT ?",
    );
    return await list.all(team, state, limit);
  }

  async byLabel(label: number, limit: number): Promise<unknown> {
    const filter = await this.statement(
      `SELECT ${TursoSubject.ISSUE} FROM issue_labels JOIN issues ON issues.id = issue_labels.issue ` +
        "WHERE issue_labels.label = ? ORDER BY issue_labels.id LIMIT ?",
    );
    return await filter.all(label + 1, limit);
  }

  async get(position: number): Promise<unknown> {
    return await (
      await this.statement(`SELECT ${TursoSubject.ISSUE} FROM issues WHERE id = ?`)
    ).get(position + 1);
  }

  async detail(position: number): Promise<unknown> {
    const id = position + 1;
    const issue = await (
      await this.statement(`SELECT ${TursoSubject.ISSUE} FROM issues WHERE id = ?`)
    ).get(id);
    const labels = await (
      await this.statement(
        "SELECT labels.* FROM issue_labels JOIN labels ON labels.id = issue_labels.label " +
          "WHERE issue_labels.issue = ? ORDER BY issue_labels.id",
      )
    ).all(id);
    const comments = await (
      await this.statement(
        "SELECT issue, author, body, created_at AS createdAt FROM comments WHERE issue = ? " +
          "ORDER BY created_at, id",
      )
    ).all(id);
    return { issue, labels, comments };
  }

  async assigned(assignee: string, limit: number): Promise<unknown> {
    const assigned = await this.statement(
      `SELECT ${TursoSubject.ISSUE} FROM issues WHERE assignee = ? ORDER BY updated_at, id LIMIT ?`,
    );
    return await assigned.all(assignee, limit);
  }

  async update(position: number, priority: number, updatedAt: number): Promise<void> {
    const update = await this.statement(
      "UPDATE issues SET priority = ?, updated_at = ? WHERE id = ?",
    );
    await update.run(priority, updatedAt, position + 1);
  }

  /** Syncs the log and checkpoints it into the database file, syncing that too. */
  async fence(): Promise<void> {
    await this.synchronous("FULL");
    await this.opened().exec("PRAGMA wal_checkpoint(TRUNCATE)");
  }

  async close(): Promise<void> {
    for (const statement of this.statements.values()) statement.close();
    this.statements.clear();
    if (this.db !== undefined) await this.fence();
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

  private opened(): Database {
    if (this.db === undefined) throw new Error("Turso subject is not open");
    return this.db;
  }

  private async statement(sql: string): Promise<Statement> {
    const cached = this.statements.get(sql);
    if (cached !== undefined) return cached;
    const prepared = await this.opened().prepare(sql);
    this.statements.set(sql, prepared);
    return prepared;
  }
}
