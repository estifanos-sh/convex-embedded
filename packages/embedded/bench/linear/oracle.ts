/**
 * What every subject must answer, computed from the dataset in memory, and the canonical external
 * row a subject's answer is compared in (SPEC.md, "Result content and order"). A subject decodes
 * its own answer into canonical rows outside the timer; the race compares their digests.
 */
import type { Dataset, Issue, Label, Write } from "./data";
import type { Decoder } from "./subject";

/** A comment as every subject answers it: its issue named by the issue's key. */
export interface Comment {
  readonly issue: string;
  readonly author: string;
  readonly body: string;
  readonly createdAt: number;
}

/** An issue's detail: the issue, its labels in the order they were linked, its comments by time. */
export interface Detail {
  readonly issue: Issue | null;
  readonly labels: readonly (Label | null)[];
  readonly comments: readonly Comment[];
}

/** Turns a subject's decoded records into canonical rows: these fields, in this order. */
export class Canonical {
  static issue(row: unknown): Issue | null {
    if (row === null || row === undefined) return null;
    const value = (key: string): unknown => Reflect.get(Object(row), key);
    return {
      key: String(value("key")),
      team: String(value("team")),
      state: String(value("state")),
      assignee: String(value("assignee")),
      priority: Number(value("priority")),
      sortOrder: Number(value("sortOrder")),
      title: String(value("title")),
      description: String(value("description")),
      createdAt: Number(value("createdAt")),
      updatedAt: Number(value("updatedAt")),
    };
  }

  static label(row: unknown): Label | null {
    if (row === null || row === undefined) return null;
    const value = (key: string): unknown => Reflect.get(Object(row), key);
    return {
      key: String(value("key")),
      name: String(value("name")),
      color: String(value("color")),
    };
  }

  /** A comment whose `issue` the subject already turned into the issue's key. */
  static comment(row: unknown): Comment {
    const value = (key: string): unknown => Reflect.get(Object(row), key);
    return {
      issue: String(value("issue")),
      author: String(value("author")),
      body: String(value("body")),
      createdAt: Number(value("createdAt")),
    };
  }

  /** The SHA-256 of a canonical value's JSON, hex. */
  static async digest(value: unknown): Promise<string> {
    const bytes = new TextEncoder().encode(JSON.stringify(value));
    const hash = new Uint8Array(await crypto.subtle.digest("SHA-256", bytes));
    return Array.from(hash, (byte) => byte.toString(16).padStart(2, "0")).join("");
  }

  /**
   * Null when `actual` is `expected`; else where they first part, short enough for a report. Both
   * are compared by digest, so IDs, order, every field and multiplicity count.
   */
  static async mismatch(actual: unknown, expected: unknown): Promise<string | null> {
    if ((await Canonical.digest(actual)) === (await Canonical.digest(expected))) return null;
    if (Array.isArray(actual) && Array.isArray(expected)) {
      if (actual.length !== expected.length) {
        return `${actual.length} rows where ${expected.length} were expected`;
      }
      const at = actual.findIndex(
        (row, index) => JSON.stringify(row) !== JSON.stringify(expected[index]),
      );
      return `row ${at}: ${JSON.stringify(actual[at]).slice(0, 160)} where ${JSON.stringify(expected[at]).slice(0, 160)} was expected`;
    }
    return `${JSON.stringify(actual).slice(0, 200)} where ${JSON.stringify(expected).slice(0, 200)} was expected`;
  }
}

/**
 * A subject's answers as records holding the canonical rows' fields, its detail as
 * `{ issue, labels, comments }`: only how a comment names its issue differs, which `key` maps.
 */
export class RowDecoder implements Decoder {
  constructor(private readonly key: (issue: unknown) => string) {}

  issues(answer: unknown): (Issue | null)[] {
    return (answer as unknown[]).map((row) => Canonical.issue(row));
  }

  issue(answer: unknown): Issue | null {
    return Canonical.issue(answer);
  }

  detail(answer: unknown): Detail {
    const { issue, labels, comments } = answer as {
      issue: unknown;
      labels: unknown[];
      comments: { issue: unknown }[];
    };
    return {
      issue: Canonical.issue(issue),
      labels: labels.map((label) => Canonical.label(label)),
      comments: comments.map((comment) =>
        Canonical.comment({ ...comment, issue: this.key(comment.issue) }),
      ),
    };
  }
}

/** The answers a correct store gives over the dataset, with every write applied in order. */
export class Oracle {
  private readonly issues: Issue[];
  private readonly lists = new Map<string, number[]>();
  private readonly byLabels: number[][];
  private readonly labelsOf: number[][];
  private readonly commentsOf: number[][];
  private readonly ofAssignee = new Map<string, number[]>();

  constructor(private readonly dataset: Dataset) {
    this.issues = dataset.issues.map((issue) => ({ ...issue }));
    dataset.issues.forEach((issue, position) => {
      const key = `${issue.team}|${issue.state}`;
      const list = this.lists.get(key) ?? [];
      list.push(position);
      this.lists.set(key, list);
      const assigned = this.ofAssignee.get(issue.assignee) ?? [];
      assigned.push(position);
      this.ofAssignee.set(issue.assignee, assigned);
    });
    // A stable sort: ties in sortOrder keep creation order.
    for (const list of this.lists.values()) {
      list.sort((a, b) => dataset.issues[a]!.sortOrder - dataset.issues[b]!.sortOrder);
    }
    this.byLabels = dataset.labels.map(() => []);
    this.labelsOf = dataset.issues.map(() => []);
    for (const link of dataset.issueLabels) {
      this.byLabels[link.label]!.push(link.issue);
      this.labelsOf[link.issue]!.push(link.label);
    }
    this.commentsOf = dataset.issues.map(() => []);
    dataset.comments.forEach((comment, position) => this.commentsOf[comment.issue]!.push(position));
  }

  apply(writes: readonly Write[]): void {
    for (const { position, priority, updatedAt } of writes) {
      this.issues[position] = { ...this.issues[position]!, priority, updatedAt };
    }
  }

  /** Issues of a team in a state by `sortOrder`, then creation. */
  list(team: string, state: string, limit: number): Issue[] {
    return (this.lists.get(`${team}|${state}`) ?? [])
      .slice(0, limit)
      .map((position) => this.issues[position]!);
  }

  /** Issues carrying a label, in the order their links were made. */
  byLabel(label: number, limit: number): Issue[] {
    return this.byLabels[label]!.slice(0, limit).map((position) => this.issues[position]!);
  }

  get(position: number): Issue {
    return this.issues[position]!;
  }

  detail(position: number): Detail {
    return {
      issue: this.issues[position]!,
      labels: this.labelsOf[position]!.map((label) => this.dataset.labels[label]!),
      comments: this.commentsOf[position]!.map((at) => {
        const comment = this.dataset.comments[at]!;
        return {
          issue: this.issues[comment.issue]!.key,
          author: comment.author,
          body: comment.body,
          createdAt: comment.createdAt,
        };
      }),
    };
  }

  /** An assignee's issues by `updatedAt`, then creation: the index a write moves a row in. */
  assigned(assignee: string, limit: number): Issue[] {
    const issues = this.issues;
    return [...(this.ofAssignee.get(assignee) ?? [])]
      .sort((a, b) => issues[a]!.updatedAt - issues[b]!.updatedAt || a - b)
      .slice(0, limit)
      .map((position) => issues[position]!);
  }

  /** Every issue in creation order. */
  hydrate(): Issue[] {
    return this.issues;
  }

  /** The bytes of the dataset as canonical JSON rows: the payload every subject stores. */
  logicalBytes(): number {
    const encoder = new TextEncoder();
    const size = (rows: readonly unknown[]) =>
      rows.reduce<number>((total, row) => total + encoder.encode(JSON.stringify(row)).length, 0);
    const { dataset } = this;
    return (
      size(dataset.issues) +
      size(dataset.labels) +
      size(
        dataset.issueLabels.map((link) => ({
          issue: dataset.issues[link.issue]!.key,
          label: dataset.labels[link.label]!.key,
        })),
      ) +
      size(dataset.comments.map((_, at) => this.commentAt(at)))
    );
  }

  private commentAt(at: number): Comment {
    const comment = this.dataset.comments[at]!;
    return { ...comment, issue: this.dataset.issues[comment.issue]!.key };
  }
}
