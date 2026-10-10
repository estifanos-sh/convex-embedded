import type {
  DocumentByName as Doc,
  GenericDatabaseReader,
  SystemDataModel,
  TableNamesInDataModel,
} from "convex/server";
import type { GenericId as Id } from "convex/values";
import type { StoreBinding } from "../storage/binding";
import type { Bound, ReadSpec, ScheduledJob, StoredDoc, TableDef } from "../storage/types";
import { EmbeddedInvalidArgumentError, EmbeddedInvariantError } from "../lib/error";
import { sha256Base64 } from "../storage/file";
import type { Effects } from "./effects";
import { hosted, known, owner } from "./doc";
import { Query, type QueryStore, type ReadTracker, typed } from "./query";
import type { Meter } from "./meter";
import { Value } from "./value";

type Table = TableNamesInDataModel<SystemDataModel>;
type SystemReader = GenericDatabaseReader<SystemDataModel>["system"];

/** Convex's system indexes on every virtual system table (convex-backend `model/src`). */
const INDEXES = [
  { name: "by_id", fields: ["_id"] },
  { name: "by_creation_time", fields: ["_creationTime"] },
];

const TABLES: ReadonlyMap<string, TableDef> = new Map(
  ["_storage", "_scheduled_functions"].map((name) => [
    name,
    { name, placement: "replicated", columns: [], indexes: INDEXES },
  ]),
);

const PAGE = 256;

/**
 * `ctx.db.system`: Convex's virtual `_storage` and `_scheduled_functions` tables, read from the
 * files and jobs the device holds. Inside a mutation, the file deletes and the jobs it scheduled or
 * canceled read back as they will commit. A query reads its whole table, as neither source is held
 * in creation order.
 */
export class System implements SystemReader {
  readonly doc: QueryStore["doc"] = {
    read: async (table, id) => (await this.row(table, id)) ?? undefined,
    page: { read: async (spec) => ({ docs: await this.page(spec), cursor: null }) },
    count: { read: () => Promise.resolve(null) },
    search: {
      read: () => Promise.reject(unsearched()),
      rows: { read: () => Promise.reject(unsearched()) },
    },
  };

  constructor(
    private readonly store: StoreBinding,
    private readonly tracker?: ReadTracker,
    private readonly effects?: Effects,
    private readonly meter?: Meter,
  ) {}

  get<T extends Table>(
    tableOrId: T | Id<T>,
    maybeId?: Id<T>,
  ): Promise<Doc<SystemDataModel, T> | null> {
    const id = maybeId ?? tableOrId;
    const minted = owner(id);
    const table = maybeId === undefined ? minted : tableOrId;
    if (table !== undefined && !table.startsWith("_"))
      throw new EmbeddedInvalidArgumentError("User tables cannot be accessed with db.system.");
    if (minted === undefined && hosted(id) === undefined)
      throw new EmbeddedInvalidArgumentError(
        `Invalid argument \`id\` for \`db.system.get\`: ${id} is not a valid Convex ID`,
      );
    if (minted !== undefined && table !== minted)
      throw new EmbeddedInvalidArgumentError(`get: id does not belong to table ${table}`);
    return typed<SystemDataModel, T>(this.charged(table, id));
  }

  query<T extends Table>(table: T): Query<SystemDataModel, T> {
    if (!table.startsWith("_"))
      throw new EmbeddedInvalidArgumentError("User tables can only be accessed from db.query().");
    const def = TABLES.get(table);
    if (def === undefined) throw new EmbeddedInvalidArgumentError(`unknown table: ${table}`);
    return new Query<SystemDataModel, T>(
      this,
      def,
      () => undefined,
      this.tracker,
      "replicated",
      undefined,
      this.meter,
    );
  }

  /** A hosted id earns the brand by its encoding; only a read through its mapping finds its row. */
  normalizeId<T extends Table>(table: T, id: string): Id<T> | null {
    if (!table.startsWith("_"))
      throw new EmbeddedInvalidArgumentError(
        "User tables can only be accessed from db.normalizeId().",
      );
    return TABLES.has(table) ? known(table, id) : null;
  }

  /**
   * The row a handler's `get` names, charged as Convex charges a point read of its table's id
   * index. A hosted id names no table, so each one's mapping is read until one holds it.
   */
  private async charged(table: string | undefined, id: string): Promise<StoredDoc | null> {
    for (const candidate of table === undefined ? TABLES.keys() : [table]) {
      if (!TABLES.has(candidate)) continue;
      const local = await this.local(candidate, id);
      if (local === undefined) continue;
      this.meter?.point(candidate, local);
      const row = await this.row(candidate, local);
      if (row !== null) this.meter?.read(row);
      return row;
    }
    return null;
  }

  /** The device's id for `id` in `table`: a local id as it is, a hosted one by its mapping. */
  private async local(table: string, id: string): Promise<string | undefined> {
    if (owner(id) !== undefined) return id;
    this.tracker?.table(changed(table));
    return (await this.store.id.hosted.read(table, id))?.localId;
  }

  /** One row by the device's id, as this function reads it. */
  private async row(table: string, id: string): Promise<StoredDoc | null> {
    this.tracker?.table(changed(table));
    switch (table) {
      case "_storage": {
        if (this.effects?.deletes.has(id) === true) return null;
        return (await this.file(id)) ?? null;
      }
      case "_scheduled_functions": {
        const staged = this.effects?.schedules.find((job) => job.jobId === id);
        const job = staged ?? (await this.store.schedule.job.read(id));
        return job === undefined ? null : this.job(job);
      }
      default:
        return null;
    }
  }

  /** A file's `_storage` document; a hosted file whose bytes have not landed loads until they do. */
  private async file(id: string): Promise<StoredDoc | undefined> {
    const metadata = await this.store.file.read(id);
    if (metadata === undefined) {
      if ((await this.store.id.read("_storage", id))?.mapping === "mapped") this.tracker?.wait?.();
      return undefined;
    }
    const { storageId, sha256, size, contentType, createdTime } = metadata;
    return {
      _id: storageId,
      _creationTime: createdTime,
      sha256: sha256Base64(sha256),
      size,
      ...(contentType === undefined ? {} : { contentType }),
    };
  }

  /**
   * A job's `_scheduled_functions` document, as convex-backend's `PublicScheduledJob` renders it:
   * its canonical path, its arguments as a one-element array, and its state renamed to `kind`.
   * The device keeps no failure message, so a failed job's `error` is empty.
   */
  private job(job: ScheduledJob): StoredDoc {
    const canceled = this.effects?.cancels.find(({ jobId }) => jobId === job.jobId);
    const { state, updatedTime } =
      canceled !== undefined && job.state === "pending"
        ? { state: "canceled" as const, updatedTime: canceled.nowMs }
        : job;
    const settled = state === "complete" || state === "failed" || state === "canceled";
    return {
      _id: job.jobId,
      _creationTime: job.createdTime,
      name: udfPath(job.name),
      args: [Value.clone(job.args)],
      scheduledTime: job.dueTime,
      ...(settled ? { completedTime: updatedTime } : {}),
      state: { ...STATES[state] },
    };
  }

  /** Every row of a system table in the read's index order, within its bounds and past its key. */
  private async page(spec: ReadSpec): Promise<StoredDoc[]> {
    const fields = [
      ...new Set([
        ...(INDEXES.find(({ name }) => name === spec.index)?.fields ?? []),
        "_creationTime",
        "_id",
      ]),
    ];
    const key = (doc: StoredDoc): unknown[] => fields.map((field) => doc[field]);
    const direction = spec.order === "desc" ? -1 : 1;
    const order = (a: readonly unknown[], b: readonly unknown[]): number => {
      for (const [at, value] of a.entries()) {
        const compared = Value.compare(value, b[at]);
        if (compared !== 0) return compared * direction;
      }
      return 0;
    };
    const after = spec.resumeAfterKey;
    return (await this.rows(spec.table))
      .filter(
        (doc) =>
          within(spec.bounds ?? [], key(doc)) &&
          (after === undefined || order(key(doc), after) > 0),
      )
      .sort((a, b) => order(key(a), key(b)));
  }

  private async rows(table: string): Promise<StoredDoc[]> {
    this.tracker?.table(changed(table));
    const rows: StoredDoc[] = [];
    switch (table) {
      case "_storage":
        for (let after: string | null = null; ;) {
          const mappings = await this.store.id.page.read("_storage", after, PAGE);
          for (const { localId, mapping } of mappings) {
            if (mapping === "deleted" || this.effects?.deletes.has(localId) === true) continue;
            const file = await this.file(localId);
            if (file !== undefined) rows.push(file);
          }
          if (mappings.length < PAGE) return rows;
          after = mappings.at(-1)?.localId ?? null;
        }
      case "_scheduled_functions":
        for (let after: string | null = null; ;) {
          const jobs = await this.store.schedule.read(after, PAGE);
          for (const job of jobs) rows.push(this.job(job));
          if (jobs.length < PAGE) break;
          after = jobs.at(-1)?.jobId ?? null;
        }
        for (const job of this.effects?.schedules ?? []) rows.push(this.job(job));
        return rows;
      default:
        throw new EmbeddedInvalidArgumentError(`unknown table: ${table}`);
    }
  }
}

/** Convex's public job states (`SystemDataModel`) for the device's. */
const STATES: Readonly<Record<ScheduledJob["state"], { kind: string; error?: string }>> = {
  pending: { kind: "pending" },
  running: { kind: "inProgress" },
  complete: { kind: "success" },
  failed: { kind: "failed", error: "" },
  canceled: { kind: "canceled" },
};

/** The table a store commit names when the system table's rows change. */
function changed(table: string): string {
  return table === "_scheduled_functions" ? "_scheduled_jobs" : table;
}

/**
 * A function name as convex-backend's `CanonicalizedUdfPath` spells it: the module with `.js` when
 * it names no extension, then the export, `default` when it names none.
 */
function udfPath(name: string): string {
  const at = name.lastIndexOf(":");
  const module = at < 0 ? name : name.slice(0, at);
  const file = module.slice(module.lastIndexOf("/") + 1);
  return `${file.lastIndexOf(".") > 0 ? module : `${module}.js`}:${at < 0 ? "default" : name.slice(at + 1)}`;
}

/** Whether a key lies inside an index read's bounds, each over the field at its position. */
function within(bounds: readonly Bound[], key: readonly unknown[]): boolean {
  return bounds.every((bound, at) => {
    const value = key[at];
    if (bound.kind === "eq") return Value.compare(value, bound.value) === 0;
    const low = bound.lowerInclusive === undefined ? 1 : Value.compare(value, bound.lower);
    const high = bound.upperInclusive === undefined ? -1 : Value.compare(value, bound.upper);
    return (
      (bound.lowerInclusive === true ? low >= 0 : low > 0) &&
      (bound.upperInclusive === true ? high <= 0 : high < 0)
    );
  });
}

function unsearched(): Error {
  return new EmbeddedInvariantError("a system table declares no search index");
}
