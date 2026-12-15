/**
 * Cost is correctness (owner, 12-10): every root operation a history commits is judged as its
 * values are. A transaction whose read a write committed past its snapshot lands in conflicts
 * (docs/spec/fields/log.yaml, Root, Spelled: a fold conflicts with no push, and two writers' pushes
 * never conflict), but a push's read of an application row it rewrites, which two plain patches
 * of one row meet alike, and the component's conflicts of a push's run that met it, which that
 * row orders (owner rulings 12-11; principles.Convex; docs/spec/fields/merge.yaml, Versioned); a push or a settle's step whose application calls the component more than once
 * crosses the boundary too often (one call an operation, 11-09); and one that reads or writes
 * more documents of a table than what it touches allows is over its bound (principles.Cost).
 */
import schema from "../../src/component/schema";
import { LIMITS } from "../../src/lib/limits";
import type { Op } from "./registry";
import { type Conflict, type Read, Versions } from "./store";
import type { Failure } from "./system";

/** What one operation may touch of a table: documents for the operation, for each record it
 * carries (a pass's step, each row it covers; a retire step, each counter it passes), and for each fold it runs, one a held field's head it writes (a push's call holds each field its records name) {@link RETIRED}, each named
 * by the rule that requires it. A table no row names allows none. */
interface Touch {
  readonly base: number;
  readonly record: number;
  readonly retired?: true;
  /** On a settle's step, each document it allows is read again by the patch or delete that
   * rewrites it, as convex-backend's `patch_inner` and `delete_inner` each `get_inner`; a push's
   * bound stays its own path's. */
  readonly rewritten?: true;
  /** Beside the operation's own, a pass for each `arrayItems` of the rows its log fences, which
   * enter passes of their own (docs/spec/fields/log.yaml, Fence). */
  readonly fenced?: true;
  readonly why: string;
}

/**
 * The documents a push or a settle's step touches beyond its rows: its caller's admission,
 * receipt and replica, the contract it is stamped with, a row's control and fence, a held field's
 * head, the chunks its ops address and their bodies, and the log rows it appends; a settle the
 * row's control, the field's head and the log rows it folds. Each is a handful an operation or a
 * record, never a count that grows with a table or a backlog.
 */
const TOUCHED: Readonly<Record<string, Touch>> = {
  admissions: { base: 1, record: 0, why: "the writer's admission (mutations/admission.yaml)" },
  receipts: {
    base: 1,
    record: 1,
    rewritten: true,
    why: "the writer's receipt and a record's, each read and then patched or retired (mutations/admission.yaml, Retired)",
  },
  replicas: { base: 1, record: 0, why: "the writer's replica (mutations/admission.yaml)" },
  contracts: { base: 1, record: 0, why: "the stamped contract (sync/reset.md, Current)" },
  keys: { base: 1, record: 0, why: "the deployment's secret (fields/disclosure.yaml)" },
  minted: { base: 0, record: 2, why: "a record's minted ids (fields/lineage.yaml)" },
  mints: { base: 0, record: 2, why: "a record's mints (fields/lineage.yaml)" },
  minters: { base: 1, record: 0, why: "the writer's minter (fields/lineage.yaml)" },
  rowControls: { base: 0, record: 2, why: "a row's control (fields/log.yaml, Control)" },
  fieldFences: { base: 0, record: 2, why: "a row's newest fence (fields/log.yaml, Fence)" },
  chunkHeads: { base: 0, record: 2, why: "a held field's head (fields/log.yaml, Root)" },
  chunkMaps: {
    base: 0,
    record: 4,
    why: "the chunks a record's ops address (fields/log.yaml, Paged)",
  },
  chunkBodies: { base: 0, record: 4, why: "the bodies of those chunks (fields/log.yaml, Paged)" },
  chunkFolds: {
    base: 0,
    record: 0,
    retired: true,
    why: "each fold's oldest kept fold it retires, found and deleted, and the next its walk stops at (fields/merge.yaml, Floor; fields/log.yaml, Hold)",
  },
  chunkNames: { base: 0, record: 2, why: "a held field's names (fields/log.yaml, Named)" },
  chunkRows: {
    base: 1,
    record: 2,
    why: "a writer's base and a record's row (fields/log.yaml, Spelled)",
  },
  chunkMarkers: { base: 1, record: 0, why: "the writer's marker (fields/merge.yaml, Row)" },
  chunkHosted: { base: 0, record: 1, why: "a hosted row a record meets (fields/log.yaml, Hosted)" },
  slices: { base: 1, record: 0, why: "the row's slice (fields/log.yaml, Slice)" },
  passes: {
    base: 1,
    record: 0,
    rewritten: true,
    fenced: true,
    why: "a pass's marker, which carries its work, read and then patched or deleted by its step, and one of each arrayItems of the rows its log fences (fields/log.yaml, Collected, Fence)",
  },
  insertions: { base: 0, record: 1, why: "a record's insert (fields/lineage.yaml)" },
};

/** The documents a component table no row of {@link TOUCHED} names allows: the operation's own
 * rows' (a field's root, rendered and pages, a row's slice of the field log). */
const ROWS = 2;

/** The component functions a handler calls itself ({@link Costs.judge}). */
const ASKED: ReadonlySet<string> = new Set([
  "fields:view",
  "fields:walk",
  "fields:named",
  "chunks:unfolded",
]);

/** The documents of the field's kept folds one fold reads: the oldest it retires, found and
 * deleted, and the next its walk stops at. */
const RETIRED = 4;

/** The component's tables: an application table's reads and writes are its handlers', which plain
 * Convex's mutation pays alike, and the scheduler's are Convex's own. */
const COMPONENT: ReadonlySet<string> = new Set(Object.keys(schema.tables));

export class Costs {
  readonly failures: Failure[] = [];
  #seen = 0;
  readonly #said = new Set<string>();

  constructor(private readonly store: Versions) {}

  add(step: number, check: Failure["check"], message: string): string {
    if (!this.#said.has(message)) {
      this.#said.add(message);
      this.failures.push({ step, check, message });
    }
    return `${check}: ${message}`;
  }

  /** A read as its range spells it: `table.index[field op, ...]` or `table._id`. */
  static range(this: void, read: Read): string {
    if (!("index" in read)) return `${read.table}._id`;
    const bounds = read.bounds.map(({ field, op }) => `${field} ${op}`).join(", ");
    return `${read.table}.${read.index}[${bounds}]${read.desc ? " desc" : ""}`;
  }

  /** Each conflict the store met since the last look, a failure each. */
  conflicts(step: number): string[] {
    const fresh = this.store.conflicts.slice(this.#seen);
    const own = ({ read, reader, rewrote }: Conflict): boolean =>
      rewrote && reader === "push" && !COMPONENT.has(read.table);
    const ordered = new Set(fresh.filter(own).map(({ attempt }) => attempt));
    const met = fresh.filter(
      (conflict) =>
        !own(conflict) && !(ordered.has(conflict.attempt) && COMPONENT.has(conflict.read.table)),
    );
    this.#seen = this.store.conflicts.length;
    return met.map(({ read, write, reader, writer }) =>
      this.add(
        step,
        "conflict",
        `${Costs.range(read)} read at ${Versions.where(read.site)} by ${read.by ?? reader} in ${reader}, written by ${write.by ?? writer} in ${writer}: OCC retries the reader`,
      ),
    );
  }

  /** A component call a handler asks for itself, as a plain handler's nested query is its own:
   * a view or walk of a field its call does not name, a lookup of an id it meets, a revision, or
   * whether a row it reads lags its fold (fields/log.yaml, Hold). */
  static #asked(this: void, name: string): boolean {
    return ASKED.has(name) || name.startsWith("rev:");
  }

  /** `op` judged: its crossings where it is a push or a settle's step, and the documents it read
   * and wrote of each table against what `records` records touch. */
  judge(op: Op, step: number, push: boolean, records: number): string[] {
    const out: string[] = [];
    const machinery = op.crossed.filter((name) => !Costs.#asked(name));
    if ((push || op.job) && machinery.length > 1) {
      const called = new Map<string, number>();
      for (const name of machinery) called.set(name, (called.get(name) ?? 0) + 1);
      out.push(
        this.add(
          step,
          "crossed",
          `${push ? "push" : `settle ${op.name}`} crosses the component: ${machinery.length} calls (${[...called].map(([name, n]) => `${name} x${n}`).join(", ")}), one allowed`,
        ),
      );
    }
    if (!push && !op.job) return out;
    const carried = Math.max(1, records);
    const folds = Math.max(1, op.tabled.written.chunkHeads ?? 0);
    const fences = Math.ceil((op.tabled.written.fieldFences ?? 0) / LIMITS.arrayItems);
    for (const what of ["read", "written"] as const)
      for (const [table, n] of Object.entries(op.tabled[what])) {
        if (!COMPONENT.has(table)) continue;
        const touch = TOUCHED[table];
        const bound =
          touch === undefined
            ? ROWS * carried
            : (touch.base + touch.record * carried) *
                (what === "read" && !push && touch.rewritten === true ? 2 : 1) +
              (touch.retired === true ? folds * RETIRED : 0) +
              (touch.fenced === true && what === "written" ? fences : 0);
        if (n <= bound) continue;
        out.push(
          this.add(
            step,
            "touched",
            `${push ? "push" : `settle ${op.name}`} ${what} ${table}: ${n} documents for ${carried} record(s), bound ${bound}${touch === undefined ? " (the operation's rows)" : ` (${touch.why})`}`,
          ),
        );
      }
    return out;
  }
}
