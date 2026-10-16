import type { GenericId } from "convex/values";

import { Linear, type Dataset, type Plan, type Write } from "./data";
import { Canonical, Oracle } from "./oracle";
import type { IoCount, Memory, ProcessMemory } from "./probe";
import type { Certificate, Subject } from "./subject";
import type { MainThread, MainThreadCost } from "./thread";

/** Per-operation times of one row, in microseconds. */
export interface Spread {
  readonly n: number;
  readonly median: number;
  readonly p25: number;
  readonly p75: number;
  readonly p95: number;
  readonly max: number;
}

/**
 * `cold` is a subject's first open in a fresh browser profile, its code fetched and compiled;
 * `storage-cold` its first pass after it opened a store it holds nothing of in memory; `warm` the
 * same pass again; `strict` and `grouped` the write tiers (SPEC.md, "Cache states", "Durability").
 */
export type Phase = "cold" | "storage-cold" | "warm" | "once" | "strict" | "grouped";

export interface Row {
  /** Where the race ran: a browser, or `node` for the Node addon. */
  browser: string;
  scale: number;
  subject: string;
  workload: string;
  phase: Phase;
  ops: number;
  /** The timed region's wall time; the bytes, for the byte rows. */
  ms: number;
  /** Each operation's time, where the row times its operations one by one. */
  perOp?: Spread;
  /** Named parts of the timed region, in ms: a startup's import, open and query; a fence. */
  parts?: Record<string, number>;
  io: IoCount | undefined;
  /** What the workload left in memory, where it can be read; reported, never gated. */
  memory: Memory | undefined;
  /** What the workload cost the page's main thread, measured in a pass of its own. */
  mainThread?: MainThreadCost;
  /** Why the subject cannot run this row's tier; the row then holds no time. */
  rejected?: string;
  /** The typed refusal a workload that writes past a bound on purpose was answered. */
  refusal?: string;
}

/** One correctness check: a subject's answers against the oracle's, compared by digest. */
export interface Check {
  scale: number;
  subject: string;
  check: string;
  pass: boolean;
  detail: string;
}

/** What the place a race runs in measures beside each subject. */
export interface Venue {
  readonly name: string;
  /** A directory to write one trace per measured workload into; timings then skew. */
  readonly trace: string | null;
  /** The workloads to measure beside `load`; all when null. */
  readonly workloads: readonly string[] | null;
  /** Starts a trace written to `path` around one workload, answering whether it could. */
  traceStart(path: string): Promise<boolean>;
  traceStop(): Promise<void>;
  /** The subject's memory after a workload, with whatever the venue measures of its own. */
  memory(subject: Subject): Promise<Memory | undefined>;
  /** The bytes the venue's storage holds, for a subject that cannot name its files. */
  usage(): Promise<number>;
  /** A main-thread probe, where the venue has a page whose main thread a subject may use. */
  thread?(): Promise<MainThread>;
}

const LIMIT = 50;
const LETTERS = "abcdefghijklmnopqrstuvwxyz";
/** More than any assignee holds at the largest scale, so a verification reads each one whole. */
const ALL = 1_000_000;

/** How much the field and file workloads write: keystrokes, list items, a file and its reads. */
export interface Sizes {
  readonly keystrokes: number;
  readonly items: number;
  readonly fileBytes: number;
  readonly fileReads: number;
  readonly pages: number;
}

type Read = "hydrate" | "list" | "filter" | "point" | "detail";

/** One read workload: its operations, how each runs, and what the oracle says each answers. */
interface Reads {
  readonly count: number;
  readonly items: readonly unknown[];
  run(item: unknown): Promise<unknown>;
  canonical(answer: unknown): unknown;
  expected(item: unknown): unknown;
}

/** One venue's race: every subject through the same Linear plan, each workload a row. */
export class Race {
  /** Every workload after `load`, in the order a race runs them: reads, then writes. */
  static readonly WORKLOADS = [
    "hydrate",
    "list",
    "filter",
    "point",
    "detail",
    "write",
    "text",
    "items",
    "page",
    "files",
  ] as const;

  readonly rows: Row[] = [];
  readonly checks: Check[] = [];
  /** What each subject raced declared about itself. */
  readonly certificates: Record<string, Certificate> = {};
  private readonly oracles = new Map<Dataset, Oracle>();

  /** `batch` is the rows each load transaction writes. */
  constructor(
    private readonly venue: Venue,
    private readonly batch: number,
    private readonly sizes: Sizes,
  ) {}

  /** The subject loaded, then every wanted workload over what it loaded. */
  async measure(subject: Subject, dataset: Dataset, plan: Plan, scale: number): Promise<void> {
    await this.load(subject, dataset, scale);
    for (const workload of Race.WORKLOADS) {
      if (this.wanted(workload)) await this.run(subject, dataset, plan, scale, workload);
    }
  }

  /** The oracle of `dataset`, carrying every write this race applied to it. */
  oracle(dataset: Dataset): Oracle {
    let oracle = this.oracles.get(dataset);
    if (oracle === undefined) {
      oracle = new Oracle(dataset);
      this.oracles.set(dataset, oracle);
    }
    return oracle;
  }

  /**
   * A subject's startup: from before its module is imported (`start` imports it and builds the
   * subject) through its open and its first list, which is checked. `cold` runs on an empty store
   * in a fresh profile; `storage-cold` on the store an earlier browser process left.
   */
  async startup(
    phase: "cold" | "storage-cold",
    scale: number,
    dataset: Dataset,
    plan: Plan,
    start: () => Promise<Subject>,
  ): Promise<Subject> {
    const [team, state] = plan.lists[0]!;
    const began = performance.now();
    const subject = await start();
    const imported = performance.now();
    await subject.open();
    const opened = performance.now();
    const answer = await subject.list(team, state, LIMIT);
    const answered = performance.now();
    this.certificates[subject.name] = subject.certificate;
    this.rows.push({
      browser: this.venue.name,
      scale,
      subject: subject.name,
      workload: "startup",
      phase,
      ops: 1,
      ms: answered - began,
      parts: { import: imported - began, open: opened - imported, query: answered - opened },
      io: await subject.io(),
      memory: await this.venue.memory(subject),
    });
    const oracle = this.oracle(dataset);
    // The store an earlier process left holds every write pass its `write` workload made.
    if (phase === "storage-cold" && this.wanted("write")) {
      if (subject.certificate.strict === null) oracle.apply(Linear.writes(plan, 0));
      oracle.apply(Linear.writes(plan, 1));
      if (this.venue.thread !== undefined) oracle.apply(Linear.writes(plan, 2));
    }
    const expected = phase === "cold" ? [] : oracle.list(team, state, LIMIT);
    await this.check(subject, scale, `startup ${phase}`, subject.decoder.issues(answer), expected);
    const storage: unknown = Reflect.get(subject, "storage");
    if (typeof storage === "string") {
      this.checks.push({
        scale,
        subject: subject.name,
        check: "storage",
        pass: true,
        detail: storage,
      });
    }
    return subject;
  }

  /**
   * Loads the dataset in the race's transactions and closes the store durably, both timed, then
   * records the bytes its files hold and checks a reopened store answers the whole dataset.
   */
  async load(subject: Subject, dataset: Dataset, scale: number, opened = false): Promise<void> {
    const size = await this.venue.usage();
    this.certificates[subject.name] = subject.certificate;
    if (!opened) await subject.open();
    const batches = Linear.batches(dataset, this.batch);
    const total = batches.reduce((rows, { from, to }) => rows + to - from, 0);
    await this.record(subject, scale, "load", "once", total, async () => {
      await subject.load(dataset, batches);
      const closing = performance.now();
      await subject.close();
      return { close: performance.now() - closing, transactions: batches.length };
    });
    for (const [workload, bytes] of [
      ["stored-bytes", (await subject.size()) ?? (await this.venue.usage()) - size],
      ["logical-bytes", this.oracle(dataset).logicalBytes()],
    ] as const) {
      this.rows.push({
        browser: this.venue.name,
        scale,
        subject: subject.name,
        workload,
        phase: "once",
        ops: 0,
        ms: bytes,
        io: undefined,
        memory: undefined,
      });
    }
    await subject.open();
    const hydrated = subject.decoder.issues(await subject.hydrate());
    await subject.close();
    await this.check(subject, scale, "load persisted", hydrated, this.oracle(dataset).hydrate());
  }

  /** One workload over what `load` left, opened and closed around it. */
  async run(
    subject: Subject,
    dataset: Dataset,
    plan: Plan,
    scale: number,
    workload: (typeof Race.WORKLOADS)[number],
  ): Promise<void> {
    if (workload === "write") return this.writes(subject, dataset, plan, scale);
    if (
      workload === "text" ||
      workload === "items" ||
      workload === "page" ||
      workload === "files"
    ) {
      return this.features(subject, scale, workload);
    }
    const reads = this.reads(subject, dataset, plan, workload);
    await this.record(subject, scale, "open", "storage-cold", 1, () => subject.open());
    let warm: Row | undefined;
    for (const phase of ["storage-cold", "warm"] as const) {
      const answers: unknown[] = [];
      warm = await this.record(subject, scale, workload, phase, reads.count, (samples) =>
        Race.each(reads.items, samples, async (item) => answers.push(await reads.run(item))),
      );
      await this.check(
        subject,
        scale,
        `${workload} ${phase}`,
        answers.map((answer) => reads.canonical(answer)),
        reads.items.map((item) => reads.expected(item)),
      );
    }
    const cost = await this.probe(() => Race.each(reads.items, [], (item) => reads.run(item)));
    if (warm !== undefined && cost !== undefined) warm.mainThread = cost;
    await subject.close();
  }

  private reads(subject: Subject, dataset: Dataset, plan: Plan, workload: Read): Reads {
    const oracle = this.oracle(dataset);
    const { decoder } = subject;
    const issues = (answer: unknown) => decoder.issues(answer);
    switch (workload) {
      case "hydrate":
        return {
          count: dataset.issues.length,
          items: [null],
          run: () => subject.hydrate(),
          canonical: issues,
          expected: () => oracle.hydrate(),
        };
      case "list":
        return {
          count: plan.lists.length,
          items: plan.lists,
          run: (item) => {
            const [team, state] = item as readonly [string, string];
            return subject.list(team, state, LIMIT);
          },
          canonical: issues,
          expected: (item) => {
            const [team, state] = item as readonly [string, string];
            return oracle.list(team, state, LIMIT);
          },
        };
      case "filter":
        return {
          count: plan.filters.length,
          items: plan.filters,
          run: (label) => subject.byLabel(label as number, LIMIT),
          canonical: issues,
          expected: (label) => oracle.byLabel(label as number, LIMIT),
        };
      case "point":
        return {
          count: plan.points.length,
          items: plan.points,
          run: (position) => subject.get(position as number),
          canonical: (answer) => decoder.issue(answer),
          expected: (position) => oracle.get(position as number),
        };
      case "detail":
        return {
          count: plan.details.length,
          items: plan.details,
          run: (position) => subject.detail(position as number),
          canonical: (answer) => decoder.detail(answer),
          expected: (position) => oracle.detail(position as number),
        };
    }
  }

  /**
   * The write tiers. `strict`: each update its own transaction, acknowledged only once a
   * persistence fence covers it. `grouped`: the same transactions acknowledged as they commit,
   * and one fence inside the timer. Each is checked against the oracle after a reopen.
   */
  private async writes(subject: Subject, dataset: Dataset, plan: Plan, scale: number) {
    const oracle = this.oracle(dataset);
    const reason = subject.certificate.strict;
    if (reason === null) {
      const writes = Linear.writes(plan, 0);
      await subject.open("strict");
      await this.record(subject, scale, "write", "strict", writes.length, (samples) =>
        Race.update(subject, writes, samples),
      );
      await subject.close();
      oracle.apply(writes);
      await this.persisted(subject, scale, "write strict", oracle, writes);
    } else {
      this.rows.push({
        browser: this.venue.name,
        scale,
        subject: subject.name,
        workload: "write",
        phase: "strict",
        ops: plan.writes.length,
        ms: 0,
        io: undefined,
        memory: undefined,
        rejected: reason,
      });
    }
    const writes = Linear.writes(plan, 1);
    await subject.open("grouped");
    const grouped = await this.record(
      subject,
      scale,
      "write",
      "grouped",
      writes.length,
      async (samples) => {
        await Race.update(subject, writes, samples);
        const fencing = performance.now();
        await subject.fence();
        return { fence: performance.now() - fencing };
      },
    );
    await subject.close();
    oracle.apply(writes);
    await this.persisted(subject, scale, "write grouped", oracle, writes);
    if (this.venue.thread === undefined) return;
    const probed = Linear.writes(plan, 2);
    await subject.open("grouped");
    grouped.mainThread = await this.probe(async () => {
      await Race.update(subject, probed, []);
      await subject.fence();
    });
    await subject.close();
    oracle.apply(probed);
    await this.persisted(subject, scale, "write probe", oracle, probed);
  }

  /** Reopens the store and checks every written issue and each written assignee's index. */
  private async persisted(
    subject: Subject,
    scale: number,
    check: string,
    oracle: Oracle,
    writes: readonly Write[],
  ): Promise<void> {
    await subject.open();
    const positions = [...new Set(writes.map((write) => write.position))];
    const rows: unknown[] = [];
    for (const position of positions) rows.push(subject.decoder.issue(await subject.get(position)));
    await this.check(
      subject,
      scale,
      `${check} rows`,
      rows,
      positions.map((position) => oracle.get(position)),
    );
    const assignees = [...new Set(positions.map((position) => oracle.get(position).assignee))];
    const lists: unknown[] = [];
    for (const assignee of assignees) {
      lists.push(subject.decoder.issues(await subject.assigned(assignee, ALL)));
    }
    await this.check(
      subject,
      scale,
      `${check} index`,
      lists,
      assignees.map((assignee) => oracle.assigned(assignee, ALL)),
    );
    await subject.close();
  }

  /** The field and file workloads, through the subject's own client: diagnostics, never ranked. */
  private async features(
    subject: Subject,
    scale: number,
    workload: "text" | "items" | "page" | "files",
  ) {
    const fields = subject.fields;
    if (fields === undefined) return;
    const { keystrokes, items, fileBytes, fileReads, pages } = this.sizes;
    await subject.open();
    if (workload === "text") {
      await this.record(subject, scale, "text", "once", keystrokes, async (samples) => {
        const id = String(await fields.mutation("notes:create", {}));
        const strokes = Array.from({ length: keystrokes }, (_, at) => LETTERS[at % 26]!);
        await Race.each(strokes, samples, (text) => fields.mutation("notes:type", { id, text }));
      });
    } else if (workload === "items") {
      let id = "";
      await this.record(subject, scale, "items", "once", items, async (samples) => {
        id = String(await fields.mutation("notes:create", {}));
        const appends = Array.from({ length: items }, (_, n) => n);
        await Race.each(appends, samples, (n) => fields.mutation("notes:append", { id, n }));
      });
      // One append past the list's items, which at the default fills the array bound: the store
      // refuses it `limitExceeded`, and the row reports that refusal instead of ending the race.
      let refusal = "none";
      const bound = await this.record(subject, scale, "items-bound", "once", 1, async () => {
        try {
          await fields.mutation("notes:append", { id, n: items });
        } catch (error) {
          refusal = Race.refusal(error);
        }
      });
      bound.refusal = refusal;
    } else if (workload === "page") {
      // Every other card holds a note, so the store says of each row whether it holds one.
      const expected = Array.from({ length: LIMIT }, (_, n) => ({
        n,
        note: n % 2 === 0 ? `note ${n}` : null,
      }));
      for (const { n, note } of expected)
        await fields.mutation("cards:seed", note === null ? { n } : { n, note });
      const reads = Array.from({ length: pages }, () => LIMIT);
      let answer: unknown;
      await this.record(subject, scale, "page", "once", pages, (samples) =>
        Race.each(reads, samples, async (limit) => {
          answer = await fields.query("cards:page", { limit });
        }),
      );
      // A device has no WebCrypto to digest with, so the page is compared as its JSON text.
      const text = JSON.stringify(answer);
      const pass = text === JSON.stringify(expected);
      this.checks.push({
        scale,
        subject: subject.name,
        check: "page cards",
        pass,
        detail: pass ? `${LIMIT} cards` : text.slice(0, 200),
      });
    } else {
      const stored: GenericId<"_storage">[] = [];
      await this.record(subject, scale, "file-store", "once", 1, async () => {
        stored.push(await fields.fileStore(fileBytes));
      });
      const reads = Array.from({ length: fileReads }, () => stored[0]!);
      // Every read at once in one action while no Blob of the file lives, then one at a time.
      await this.record(subject, scale, "file-get-all", "once", fileReads, () =>
        fields.fileGet(stored[0]!, fileReads),
      );
      await this.record(subject, scale, "file-get", "once", fileReads, (samples) =>
        Race.each(reads, samples, (id) => fields.fileGet(id, 1)),
      );
      await this.record(subject, scale, "file-url", "once", fileReads, (samples) =>
        Race.each(reads, samples, (id) => fields.fileUrl(id)),
      );
    }
    await subject.close();
  }

  /** A refusal as its code and reason (`EMBEDDED_INADMISSIBLE limitExceeded`), else its message. */
  private static refusal(error: unknown): string {
    const code: unknown = Reflect.get(Object(error), "code");
    const reason: unknown = Reflect.get(Object(error), "refusal");
    if (typeof code === "string") return typeof reason === "string" ? `${code} ${reason}` : code;
    return error instanceof Error ? error.message : String(error);
  }

  wanted(workload: string): boolean {
    return this.venue.workloads === null || this.venue.workloads.includes(workload);
  }

  /** Runs `work` on each item in order, pushing each one's time in µs to `samples`. */
  private static async each<T>(
    items: readonly T[],
    samples: number[],
    work: (item: T) => Promise<unknown>,
  ): Promise<void> {
    for (const item of items) {
      const started = performance.now();
      await work(item);
      samples.push((performance.now() - started) * 1000);
    }
  }

  private static update(subject: Subject, writes: readonly Write[], samples: number[]) {
    return Race.each(writes, samples, ({ position, priority, updatedAt }) =>
      subject.update(position, priority, updatedAt),
    );
  }

  /** `work` under the main-thread probe, where the venue has one; never timed. */
  private async probe(work: () => Promise<unknown>): Promise<MainThreadCost | undefined> {
    if (this.venue.thread === undefined) return undefined;
    const thread = await this.venue.thread();
    thread.start();
    await work();
    return await thread.stop();
  }

  /** Compares canonical answers with the oracle's by digest, recording the check. */
  private async check(
    subject: Subject,
    scale: number,
    check: string,
    actual: unknown,
    expected: unknown,
  ): Promise<void> {
    const mismatch = await Canonical.mismatch(actual, expected);
    this.checks.push({
      scale,
      subject: subject.name,
      check,
      pass: mismatch === null,
      detail: mismatch ?? (await Canonical.digest(actual)).slice(0, 16),
    });
    if (mismatch !== null) console.error(subject.name, scale, check, "FAILED", mismatch);
  }

  /** The rows as text, one a line, then every failed check, for the console. */
  table(): string {
    return this.rows
      .map((row) =>
        [
          row.scale,
          row.subject.padEnd(18),
          row.workload.padEnd(13),
          row.phase.padEnd(12),
          String(row.ops).padStart(7),
          Race.value(row).padStart(12),
          row.perOp === undefined ? "" : `median ${row.perOp.median.toFixed(0)} µs`,
          memoryText(row.memory),
        ].join("  "),
      )
      .concat(
        this.checks
          .filter((check) => !check.pass)
          .map((check) => `FAILED ${check.subject} ${check.scale} ${check.check}: ${check.detail}`),
      )
      .join("\n");
  }

  private static value(row: Row): string {
    if (row.rejected !== undefined) return "rejected";
    if (row.workload.endsWith("-bytes")) return `${(row.ms / 1024 / 1024).toFixed(1)} MiB`;
    return `${row.ms.toFixed(1)} ms`;
  }

  /** Times `work`; what it answers, when an object of numbers, is the row's named parts in ms. */
  private async record(
    subject: Subject,
    scale: number,
    workload: string,
    phase: Phase,
    ops: number,
    work: (samples: number[]) => Promise<unknown>,
  ): Promise<Row> {
    const venue = this.venue;
    await subject.io();
    const traced =
      venue.trace !== null &&
      (await venue.traceStart(
        `${venue.trace}/${venue.name}-${scale}-${subject.name}-${workload}-${phase}.json`,
      ));
    const samples: number[] = [];
    const started = performance.now();
    const done = await work(samples);
    const ms = performance.now() - started;
    if (traced) await venue.traceStop();
    const row: Row = {
      browser: venue.name,
      scale,
      subject: subject.name,
      workload,
      phase,
      ops,
      ms,
      ...(samples.length > 1 ? { perOp: Race.spread(samples) } : {}),
      ...(Race.parts(done) === undefined ? {} : { parts: Race.parts(done) }),
      memory: await venue.memory(subject),
      io: await subject.io(),
    };
    this.rows.push(row);
    console.info(subject.name, scale, workload, phase, `${ms.toFixed(1)} ms`);
    return row;
  }

  private static parts(done: unknown): Record<string, number> | undefined {
    if (typeof done !== "object" || done === null || Array.isArray(done)) return undefined;
    const entries = Object.entries(done);
    return entries.length > 0 && entries.every(([, value]) => typeof value === "number")
      ? Object.fromEntries(entries)
      : undefined;
  }

  private static spread(samples: number[]): Spread {
    const sorted = [...samples].sort((a, b) => a - b);
    const at = (q: number) => sorted[Math.min(sorted.length - 1, Math.floor(q * sorted.length))]!;
    return {
      n: sorted.length,
      median: at(0.5),
      p25: at(0.25),
      p75: at(0.75),
      p95: at(0.95),
      max: sorted[sorted.length - 1]!,
    };
  }
}

function memoryText(memory: Memory | undefined): string {
  if (memory === undefined) return "";
  const mib = (bytes: number) => `${(bytes / 1024 / 1024).toFixed(1)}MiB`;
  return [
    memory.wasmBytes === undefined ? "" : `wasm ${mib(memory.wasmBytes)}`,
    memory.heap === undefined
      ? ""
      : `heap peak ${mib(memory.heap.peak)} live ${mib(memory.heap.live)} blocks ${memory.heap.blocks}`,
    memory.jsBytes === undefined ? "" : `js ${mib(memory.jsBytes)}`,
    memory.process === undefined ? "" : processText(memory.process, mib),
  ]
    .filter((part) => part !== "")
    .join(" ");
}

function processText(memory: ProcessMemory, mib: (bytes: number) => string): string {
  const { footprint, footprintPeak, pss, uss } = memory;
  return [
    footprint === undefined ? "" : `footprint ${mib(footprint)} peak ${mib(footprintPeak ?? 0)}`,
    pss === undefined ? "" : `pss ${mib(pss)} uss ${mib(uss ?? 0)}`,
    `v8 ${mib(memory.heapUsed)}/${mib(memory.heapTotal)}`,
    `rss ${mib(memory.rss)} external ${mib(memory.external)} arrayBuffers ${mib(memory.arrayBuffers)} maxRSS ${mib(memory.maxRss)}`,
  ]
    .filter((part) => part !== "")
    .join(" ");
}
