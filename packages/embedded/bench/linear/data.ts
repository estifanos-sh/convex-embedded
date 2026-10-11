/**
 * The Linear-shaped dataset every store under comparison loads: teams with workflow states, users,
 * labels, and issues with label relations and comments, drawn from one seed so every store and
 * every browser holds the same bytes.
 */

export interface Issue {
  readonly key: string;
  readonly team: string;
  readonly state: string;
  readonly assignee: string;
  readonly priority: number;
  readonly sortOrder: number;
  readonly title: string;
  readonly description: string;
  readonly createdAt: number;
  readonly updatedAt: number;
}

export interface Label {
  readonly key: string;
  readonly name: string;
  readonly color: string;
}

/** An issue's label, by the issue's and the label's position in the dataset. */
export interface IssueLabel {
  readonly issue: number;
  readonly label: number;
}

export interface Comment {
  readonly issue: number;
  readonly author: string;
  readonly body: string;
  readonly createdAt: number;
}

export interface Dataset {
  readonly seed: number;
  readonly issues: readonly Issue[];
  readonly labels: readonly Label[];
  readonly issueLabels: readonly IssueLabel[];
  readonly comments: readonly Comment[];
  readonly teams: readonly string[];
  readonly states: readonly string[];
  readonly users: readonly string[];
}

/** The tables a load writes, in the order every subject writes them. */
export type Table = "issues" | "labels" | "issueLabels" | "comments";

/**
 * One load transaction: the rows `[from, to)` of one table. Every subject commits exactly these
 * transactions, in this order, so their load boundaries are equal.
 */
export interface Batch {
  readonly table: Table;
  readonly from: number;
  readonly to: number;
}

/** One update a write pass makes: the issue at `position` given `priority` and `updatedAt`. */
export interface Write {
  readonly position: number;
  readonly priority: number;
  readonly updatedAt: number;
}

/** The reads and writes each workload issues, drawn from the same seed as the dataset. */
export interface Plan {
  /** `(team, state)` pairs the list workload pages. */
  readonly lists: readonly (readonly [string, string])[];
  /** Label positions the relation-filter workload follows. */
  readonly filters: readonly number[];
  /** Issue positions the point-read workload reads. */
  readonly points: readonly number[];
  /** Issue positions the detail workload opens (the issue, its labels and its comments). */
  readonly details: readonly number[];
  /** Issue positions the write workload updates, one transaction each. */
  readonly writes: readonly number[];
}

const TEAMS = 10;
const STATES = ["backlog", "todo", "progress", "review", "done", "canceled"] as const;
const USERS = 100;
const LABELS = 50;
const WORDS = [
  "sync",
  "cache",
  "layout",
  "crash",
  "button",
  "migration",
  "index",
  "query",
  "latency",
  "offline",
  "editor",
  "comment",
  "filter",
  "sidebar",
  "search",
  "import",
  "export",
  "billing",
  "webhook",
  "keyboard",
  "shortcut",
  "tooltip",
  "render",
  "scroll",
];
const EPOCH_MS = 1_700_000_000_000;
/** Later than every `updatedAt` the dataset draws, so a written issue moves to its assignee's end. */
const WRITTEN_MS = 1_800_000_000_000;
const TABLES: readonly Table[] = ["issues", "labels", "issueLabels", "comments"];

/** mulberry32: a small, fast, deterministic generator; statistical quality is irrelevant here. */
export class Random {
  private state: number;

  constructor(seed: number) {
    this.state = seed >>> 0;
  }

  next(): number {
    this.state = (this.state + 0x6d2b79f5) >>> 0;
    let t = this.state;
    t = Math.imul(t ^ (t >>> 15), t | 1);
    t ^= t + Math.imul(t ^ (t >>> 7), t | 61);
    return ((t ^ (t >>> 14)) >>> 0) / 4_294_967_296;
  }

  below(bound: number): number {
    return Math.floor(this.next() * bound);
  }

  words(count: number): string {
    const out: string[] = [];
    for (let index = 0; index < count; index += 1) out.push(WORDS[this.below(WORDS.length)]!);
    return out.join(" ");
  }
}

export class Linear {
  static dataset(issues: number, seed: number): Dataset {
    const random = new Random(seed);
    const teams = Array.from({ length: TEAMS }, (_, index) => `team-${index}`);
    const users = Array.from({ length: USERS }, (_, index) => `user-${index}`);
    const labels = Array.from({ length: LABELS }, (_, index) => ({
      key: `label-${index}`,
      name: random.words(2),
      color: `#${random.below(0xffffff).toString(16).padStart(6, "0")}`,
    }));
    const rows: Issue[] = [];
    const issueLabels: IssueLabel[] = [];
    const comments: Comment[] = [];
    for (let index = 0; index < issues; index += 1) {
      const createdAt = EPOCH_MS + index * 60_000;
      const team = teams[random.below(TEAMS)]!;
      rows.push({
        key: `${team.toUpperCase()}-${index}`,
        team,
        state: STATES[random.below(STATES.length)]!,
        assignee: users[random.below(USERS)]!,
        priority: random.below(5),
        sortOrder: random.next() * 1_000_000,
        title: random.words(4 + random.below(6)),
        description: random.words(30 + random.below(90)),
        createdAt,
        updatedAt: createdAt + random.below(86_400_000),
      });
      const labelCount = random.below(4);
      const seen = new Set<number>();
      for (let count = 0; count < labelCount; count += 1) {
        const label = random.below(LABELS);
        if (seen.has(label)) continue;
        seen.add(label);
        issueLabels.push({ issue: index, label });
      }
      const commentCount = random.below(7);
      for (let count = 0; count < commentCount; count += 1) {
        comments.push({
          issue: index,
          author: users[random.below(USERS)]!,
          body: random.words(8 + random.below(40)),
          createdAt: createdAt + (count + 1) * 3_600_000,
        });
      }
    }
    return { seed, issues: rows, labels, issueLabels, comments, teams, states: [...STATES], users };
  }

  static plan(dataset: Dataset, operations: number): Plan {
    const random = new Random(dataset.seed ^ 0x5eed);
    const issues = dataset.issues.length;
    const draw = (bound: number) => Array.from({ length: operations }, () => random.below(bound));
    return {
      lists: Array.from(
        { length: operations },
        () =>
          [
            dataset.teams[random.below(dataset.teams.length)]!,
            dataset.states[random.below(dataset.states.length)]!,
          ] as const,
      ),
      filters: draw(dataset.labels.length),
      points: draw(issues),
      details: draw(issues),
      writes: draw(issues),
    };
  }

  /** The load's transactions: each table in order, `batch` rows a transaction. */
  static batches(dataset: Dataset, batch: number): Batch[] {
    const out: Batch[] = [];
    for (const table of TABLES) {
      const rows = dataset[table].length;
      for (let from = 0; from < rows; from += batch) {
        out.push({ table, from, to: Math.min(rows, from + batch) });
      }
    }
    return out;
  }

  /**
   * The updates write pass `pass` makes, one a transaction: deterministic values, so the oracle
   * knows what every row holds after any sequence of passes.
   */
  static writes(plan: Plan, pass: number): Write[] {
    return plan.writes.map((position, index) => ({
      position,
      priority: (index + pass) % 5,
      updatedAt: WRITTEN_MS + pass * 1_000_000 + index,
    }));
  }
}
