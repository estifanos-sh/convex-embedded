import type { GenericId } from "convex/values";

import type { Batch, Dataset } from "./data";
import * as functions from "./local/linear";
import { RowDecoder } from "./oracle";

/** A client's two calls, as each host's embedded client makes them. */
export interface Calls {
  query(reference: unknown, args: Record<string, unknown>): Promise<unknown>;
  mutation(reference: unknown, args: Record<string, unknown>): Promise<unknown>;
}

/** The ids a load minted, which a later process reads back to address the rows. */
export interface Ids {
  readonly issues: GenericId<"issues">[];
  readonly labels: GenericId<"labels">[];
  readonly keys: string[];
}

/**
 * The Linear workloads through the bench application's device functions (`local/linear.ts`), on
 * whichever host's embedded client: the browser's, the Node addon's or the Expo module's.
 */
export class LinearApp {
  private ids: Ids = { issues: [], labels: [], keys: [] };
  private keyOf = new Map<string, string>();
  /** Convex documents; a comment names its issue by id. */
  readonly decoder = new RowDecoder((issue) => this.keyOf.get(String(issue)) ?? String(issue));

  constructor(private readonly calls: () => Calls) {}

  get minted(): Ids {
    return this.ids;
  }

  set minted(ids: Ids) {
    this.ids = ids;
    this.keyOf = new Map(ids.issues.map((id, at) => [id, ids.keys[at]!]));
  }

  async load(dataset: Dataset, batches: readonly Batch[]): Promise<void> {
    const issues: GenericId<"issues">[] = [];
    const labels: GenericId<"labels">[] = [];
    const calls = this.calls();
    for (const { table, from, to } of batches) {
      if (table === "issues") {
        const rows = dataset.issues.slice(from, to);
        issues.push(...((await calls.mutation(functions.insertIssues, { rows })) as typeof issues));
      } else if (table === "labels") {
        const rows = dataset.labels.slice(from, to);
        labels.push(...((await calls.mutation(functions.insertLabels, { rows })) as typeof labels));
      } else if (table === "issueLabels") {
        const rows = dataset.issueLabels
          .slice(from, to)
          .map((row) => ({ issue: issues[row.issue]!, label: labels[row.label]! }));
        await calls.mutation(functions.insertIssueLabels, { rows });
      } else {
        const rows = dataset.comments
          .slice(from, to)
          .map((row) => ({ ...row, issue: issues[row.issue]! }));
        await calls.mutation(functions.insertComments, { rows });
      }
    }
    this.minted = { issues, labels, keys: dataset.issues.map((issue) => issue.key) };
  }

  /** Every issue a page of 1,000 at a time, in creation order. */
  async hydrate(): Promise<unknown[]> {
    const calls = this.calls();
    const rows: unknown[] = [];
    let cursor: string | null = null;
    for (;;) {
      const page = (await calls.query(functions.issuesPage, { cursor, numItems: 1000 })) as {
        page: unknown[];
        isDone: boolean;
        continueCursor: string;
      };
      rows.push(...page.page);
      if (page.isDone) return rows;
      cursor = page.continueCursor;
    }
  }

  list(team: string, state: string, limit: number): Promise<unknown> {
    return this.calls().query(functions.list, { team, state, limit });
  }

  byLabel(label: number, limit: number): Promise<unknown> {
    return this.calls().query(functions.byLabel, { label: this.ids.labels[label]!, limit });
  }

  get(position: number): Promise<unknown> {
    return this.calls().query(functions.get, { id: this.ids.issues[position]! });
  }

  detail(position: number): Promise<unknown> {
    return this.calls().query(functions.detail, { id: this.ids.issues[position]! });
  }

  assigned(assignee: string, limit: number): Promise<unknown> {
    return this.calls().query(functions.assigned, { assignee, limit });
  }

  async update(position: number, priority: number, updatedAt: number): Promise<void> {
    await this.calls().mutation(functions.update, {
      id: this.ids.issues[position]!,
      priority,
      updatedAt,
    });
  }
}
