import type { GenericId } from "convex/values";

import type { Dataset, Plan } from "./data";
import type { IoCount, Memory, ProcessMemory } from "./probe";
import type { Subject } from "./subject";

export interface Row {
  /** Where the race ran: a browser, or `node` for the Node addon. */
  browser: string;
  scale: number;
  subject: string;
  workload: string;
  /**
   * `cold` runs first in a fresh worker and pays compiling the code it reaches; `cold-excl-compile`
   * runs after a warm-up query of another shape that reads none of its blocks, so its code is
   * compiled and none of its data cached.
   */
  phase: "cold" | "cold-excl-compile" | "warm" | "once";
  ops: number;
  ms: number;
  io: IoCount | undefined;
  /** What the workload left in memory, where it can be read; reported, never gated. */
  memory: Memory | undefined;
  /** The typed refusal a workload that writes past a bound on purpose was answered. */
  refusal?: string;
}

/** What the place a race runs in measures beside each subject. */
export interface Venue {
  readonly name: string;
  /** A directory to write one trace per measured workload into; timings then skew. */
  readonly trace: string | null;
  /** The workloads to measure beside `load`, which runs untraced unless named; all when null. */
  readonly workloads: readonly string[] | null;
  /** Starts a trace written to `path` around one workload, answering whether it could. */
  traceStart(path: string): Promise<boolean>;
  traceStop(): Promise<void>;
  /** The subject's memory after a workload, with whatever the venue measures of its own. */
  memory(subject: Subject): Promise<Memory | undefined>;
  /** The bytes the venue's storage holds, for a subject that cannot name its files. */
  usage(): Promise<number>;
}

const LIMIT = 50;
const LETTERS = "abcdefghijklmnopqrstuvwxyz";

/** How much the field and file workloads write: keystrokes, list items, a file and its reads. */
export interface Sizes {
  readonly keystrokes: number;
  readonly items: number;
  readonly fileBytes: number;
  readonly fileReads: number;
}

/** One venue's race: every subject through the same Linear plan, each workload a row. */
export class Race {
  /** Every workload after `load`, in the order a race runs them. */
  static readonly WORKLOADS = [
    "first-list",
    "hydrate",
    "list",
    "filter",
    "point",
    "detail",
    "write",
    "text",
    "items",
    "files",
  ] as const;

  readonly rows: Row[] = [];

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

  /** Loads the dataset, then records the bytes the subject's files hold. */
  async load(subject: Subject, dataset: Dataset, scale: number): Promise<void> {
    const size = await this.venue.usage();
    await subject.open();
    const total =
      dataset.issues.length +
      dataset.labels.length +
      dataset.issueLabels.length +
      dataset.comments.length;
    await this.record(subject, scale, "load", "once", total, () =>
      subject.load(dataset, this.batch),
    );
    await subject.close();
    this.rows.push({
      browser: this.venue.name,
      scale,
      subject: subject.name,
      workload: "stored-bytes",
      phase: "once",
      ops: 0,
      ms: (await subject.size()) ?? (await this.venue.usage()) - size,
      io: undefined,
      memory: undefined,
    });
  }

  /** One workload over what `load` left, opened and closed around it. */
  async run(
    subject: Subject,
    dataset: Dataset,
    plan: Plan,
    scale: number,
    workload: (typeof Race.WORKLOADS)[number],
  ): Promise<void> {
    const [team, state] = plan.lists[0]!;
    const reads: Record<string, [number, () => Promise<unknown>]> = {
      "first-list": [1, () => subject.list(team, state, LIMIT)],
      hydrate: [dataset.issues.length, () => subject.hydrate()],
      list: [plan.lists.length, () => sequence(plan.lists, ([t, s]) => subject.list(t, s, LIMIT))],
      filter: [plan.filters.length, () => sequence(plan.filters, (l) => subject.byLabel(l, LIMIT))],
      point: [plan.points.length, () => sequence(plan.points, (p) => subject.get(p))],
      detail: [plan.details.length, () => sequence(plan.details, (p) => subject.detail(p))],
    };
    const read = reads[workload];
    if (read !== undefined) {
      const [ops, work] = read;
      await this.record(subject, scale, "open", "cold", 1, () => subject.open());
      await this.record(subject, scale, workload, "cold", ops, work);
      await this.record(subject, scale, workload, "warm", ops, work);
      await subject.close();
      if (workload !== "first-list") return;
      await subject.open();
      await subject.detail(warmup(dataset, team));
      await this.record(subject, scale, "first-list", "cold-excl-compile", 1, () =>
        subject.list(team, state, LIMIT),
      );
      await subject.close();
      return;
    }
    if (workload === "write") {
      await subject.open();
      await this.record(subject, scale, "write", "once", plan.writes.length, () =>
        sequence(plan.writes, (p, index) => subject.update(p, index % 5, Date.now())),
      );
      await subject.close();
      return;
    }
    const fields = subject.fields;
    if (fields === undefined) return;
    const { keystrokes, items, fileBytes, fileReads } = this.sizes;
    await subject.open();
    if (workload === "text") {
      await this.record(subject, scale, "text", "once", keystrokes, async () => {
        const id = String(await fields.mutation("notes:create", {}));
        for (let at = 0; at < keystrokes; at += 1) {
          await fields.mutation("notes:type", { id, text: LETTERS[at % LETTERS.length]! });
        }
      });
    } else if (workload === "items") {
      let id = "";
      await this.record(subject, scale, "items", "once", items, async () => {
        id = String(await fields.mutation("notes:create", {}));
        for (let n = 0; n < items; n += 1) await fields.mutation("notes:append", { id, n });
      });
      // One append past the list's items, which at the default fills the array bound: the store
      // refuses it `limitExceeded`, and the row reports that refusal instead of ending the race.
      let refusal = "none";
      await this.record(subject, scale, "items-bound", "once", 1, async () => {
        try {
          await fields.mutation("notes:append", { id, n: items });
        } catch (error) {
          refusal = Race.refusal(error);
        }
      });
      const bound = this.rows.at(-1);
      if (bound !== undefined) bound.refusal = refusal;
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
      await this.record(subject, scale, "file-get", "once", fileReads, () =>
        sequence(reads, (id) => fields.fileGet(id, 1)),
      );
      await this.record(subject, scale, "file-url", "once", fileReads, () =>
        sequence(reads, (id) => fields.fileUrl(id)),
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

  /** The rows as text, one a line, for the console. */
  table(): string {
    return this.rows
      .map((row) =>
        [
          row.scale,
          row.subject.padEnd(18),
          row.workload.padEnd(12),
          row.phase.padEnd(5),
          String(row.ops).padStart(7),
          row.workload === "stored-bytes"
            ? `${(row.ms / 1024 / 1024).toFixed(1)} MiB`.padStart(12)
            : `${row.ms.toFixed(1)} ms`.padStart(12),
          row.io === undefined
            ? ""
            : `r ${row.io.reads}/${(row.io.readBytes / 1024).toFixed(0)}KiB/${row.io.readMs.toFixed(0)}ms w ${row.io.writes}/${(row.io.writeBytes / 1024).toFixed(0)}KiB/${row.io.writeMs.toFixed(0)}ms f ${row.io.flushes}/${row.io.flushMs.toFixed(0)}ms${row.io.wasmMs > 0 ? ` wasm ${row.io.wasmMs.toFixed(0)}ms` : ""}`,
          memoryText(row.memory),
        ].join("  "),
      )
      .join("\n");
  }

  private async record(
    subject: Subject,
    scale: number,
    workload: string,
    phase: Row["phase"],
    ops: number,
    work: () => Promise<unknown>,
  ): Promise<void> {
    const venue = this.venue;
    await subject.io();
    const traced =
      venue.trace !== null &&
      this.wanted(workload) &&
      (await venue.traceStart(
        `${venue.trace}/${venue.name}-${scale}-${subject.name}-${workload}-${phase}.json`,
      ));
    const started = performance.now();
    await work();
    const ms = performance.now() - started;
    if (traced) await venue.traceStop();
    const memory = await venue.memory(subject);
    this.rows.push({
      browser: venue.name,
      scale,
      subject: subject.name,
      workload,
      phase,
      ops,
      ms,
      io: await subject.io(),
      memory,
    });
    console.info(subject.name, scale, workload, phase, `${ms.toFixed(1)} ms`);
  }
}

/**
 * The issue whose detail compiles the first list's code: the last one outside the list's team, so
 * its row, labels and comments share no block with the list's index range or its rows.
 */
function warmup(dataset: Dataset, team: string): number {
  return dataset.issues.findLastIndex((issue) => issue.team !== team);
}

export async function sequence<T>(
  items: readonly T[],
  work: (item: T, index: number) => Promise<unknown>,
): Promise<void> {
  for (const [index, item] of items.entries()) await work(item, index);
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
