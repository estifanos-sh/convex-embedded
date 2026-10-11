import type {
  DocumentByName as Doc,
  GenericDatabaseReader,
  SystemDataModel,
  TableNamesInDataModel,
} from "convex/server";
import type { GenericId as Id } from "convex/values";
import type { StoreBinding } from "../storage/binding";
import type {
  Bound,
  DocPage,
  FileMetadata,
  ReadSpec,
  ScheduledJob,
  StoredDoc,
  TableDef,
  Walk,
} from "../storage/types";
import { EmbeddedInvalidArgumentError, EmbeddedInvariantError } from "../lib/error";
import { sha256Base64 } from "../storage/file";
import type { Effects } from "./effects";
import { hosted, known, localized, owner } from "./doc";
import { Query, type QueryStore, type ReadTracker, typed } from "./query";
import type { Meter } from "./meter";
import type { Staged } from "./transaction";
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
 * files and jobs the device holds, each walked in the store by creation time or by id. Inside a
 * mutation, the file deletes and the jobs it scheduled or canceled read back as they will commit.
 */
export class System implements SystemReader {
  readonly doc: QueryStore["doc"] = {
    read: (table, ids) =>
      Promise.all(ids.map(async (id) => (await this.row(table, id)) ?? undefined)),
    page: { read: (spec) => this.page(spec) },
    count: { read: () => Promise.resolve(null) },
    filter: {
      read: (filters, rows) => this.store.doc.filter.read(filters, rows),
    },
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
    private readonly mappings?: Staged,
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

  /**
   * A hosted id normalizes to the device's id for it. A file's alias is recorded, as a pull
   * records one, so the file adopts it when it arrives; no hosted job ever reaches the device.
   */
  normalizeId<T extends Table>(table: T, id: string): Id<T> | null {
    if (!table.startsWith("_"))
      throw new EmbeddedInvalidArgumentError(
        "User tables can only be accessed from db.normalizeId().",
      );
    if (!TABLES.has(table)) return null;
    if (owner(id) !== undefined || hosted(id) === undefined || this.store.remote === undefined)
      return known(table, id);
    const local = localized(this.store, table, id);
    if (local === null) return null;
    if (!local.mapped && table === "_storage")
      this.mappings?.alias(table, local.id, id, this.store.clock.read());
    return known(table, local.id);
  }

  /**
   * The row a handler's `get` names, charged as Convex charges a point read of its table's id
   * index; a system document counts toward no user read total. A hosted id names no table, so each
   * one's mapping is read until one holds it.
   */
  private async charged(table: string | undefined, id: string): Promise<StoredDoc | null> {
    for (const candidate of table === undefined ? TABLES.keys() : [table]) {
      if (!TABLES.has(candidate)) continue;
      const local = await this.local(candidate, id);
      if (local === undefined) continue;
      this.meter?.point(candidate, local);
      return await this.row(candidate, local);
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
    return rendered(metadata);
  }

  /**
   * A job's `_scheduled_functions` document, as convex-backend's `PublicScheduledJob` renders it:
   * its canonical path, its arguments as a one-element array, and its state renamed to `kind`,
   * a failed one's with its error.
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
      state:
        state === "failed" ? { kind: "failed", error: job.error ?? "" } : { kind: STATES[state] },
    };
  }

  /**
   * One page of a system table in the read's index order, walked in the store from the read's
   * cursor, its resumption key or its near bound, and ended at its far bound. The jobs a mutation
   * scheduled are laid in where they fall.
   */
  private async page(spec: ReadSpec): Promise<DocPage> {
    this.tracker?.table(changed(spec.table));
    if (spec.table === "_storage" && (await this.store.file.waiting.read())) this.tracker?.wait?.();
    const created = spec.index !== "by_id";
    const fields = created ? ["_creationTime", "_id"] : ["_id", "_creationTime"];
    const key = (doc: StoredDoc): unknown[] => fields.map((field) => doc[field]);
    const direction = spec.order === "desc" ? -1 : 1;
    const order = (a: readonly unknown[], b: readonly unknown[]): number => {
      for (const [at, value] of a.entries()) {
        const compared = Value.compare(value, b[at]);
        if (compared !== 0) return compared * direction;
      }
      return 0;
    };
    const bounds = spec.bounds ?? [];
    const after = spec.cursor === undefined ? spec.resumeAfterKey : decodeKey(spec.cursor, created);
    if (spec.cursor !== undefined && after === undefined)
      throw new EmbeddedInvalidArgumentError(`invalid pagination cursor: ${spec.cursor}`);
    const walk: Walk = {
      created,
      order: spec.order,
      limit: Math.max(1, spec.pageSize ?? PAGE),
      ...start(created, spec.order, bounds[0], after),
    };
    const { rows, end } = await this.walk(spec.table, walk);
    const near =
      after === undefined && !created && bounds[0]?.kind === "range"
        ? await this.edge(spec.table, spec.order, bounds[0])
        : undefined;
    const staged = (spec.table === "_scheduled_functions" ? (this.effects?.schedules ?? []) : [])
      .map((job) => this.job(job))
      .filter(
        (doc) =>
          (after === undefined || order(key(doc), after) > 0) &&
          (end === undefined || order(key(doc), end) <= 0),
      );
    const byId = new Map<string, StoredDoc>();
    for (const doc of [...(near === undefined ? [] : [near]), ...rows, ...staged])
      if (within(bounds, key(doc))) byId.set(doc._id, doc);
    const docs = [...byId.values()].sort((a, b) => order(key(a), key(b)));
    return {
      docs,
      cursor: end !== undefined && within(bounds, end) ? JSON.stringify(end) : null,
    };
  }

  /**
   * The rows `walk` reads of a system table, as this function sees them, and the store key of the
   * last entry when the walk filled its page, which the next page walks past.
   */
  private async walk(
    table: string,
    walk: Walk,
  ): Promise<{ rows: StoredDoc[]; end: unknown[] | undefined }> {
    const place = (time: number, id: string): unknown[] => (walk.created ? [time, id] : [id, time]);
    switch (table) {
      case "_storage": {
        const files = await this.store.file.page.read(walk);
        const last = files.length === walk.limit ? files.at(-1) : undefined;
        return {
          rows: files
            .filter(({ storageId }) => this.effects?.deletes.has(storageId) !== true)
            .map(rendered),
          end: last === undefined ? undefined : place(last.createdTime, last.storageId),
        };
      }
      case "_scheduled_functions": {
        const jobs = await this.store.schedule.read(walk);
        const last = jobs.length === walk.limit ? jobs.at(-1) : undefined;
        return {
          rows: jobs.map((job) => this.job(job)),
          end: last === undefined ? undefined : place(last.createdTime, last.jobId),
        };
      }
      default:
        throw new EmbeddedInvalidArgumentError(`unknown table: ${table}`);
    }
  }

  /** The row an inclusive id bound names, which a walk past that id leaves out. */
  private async edge(
    table: string,
    order: "asc" | "desc",
    bound: Extract<Bound, { kind: "range" }>,
  ): Promise<StoredDoc | undefined> {
    const [value, inclusive] =
      order === "asc" ? [bound.lower, bound.lowerInclusive] : [bound.upper, bound.upperInclusive];
    if (inclusive !== true || typeof value !== "string") return undefined;
    return (await this.row(table, value)) ?? undefined;
  }
}

/**
 * Where a walk starts: past the key it resumes after, else at its near bound. By creation time a
 * bound is a time, and the device's are whole milliseconds; by id an inclusive bound's own row is
 * read apart (`edge`), as the walk starts past it.
 */
function start(
  created: boolean,
  order: "asc" | "desc",
  bound: Bound | undefined,
  after: readonly unknown[] | undefined,
): Pick<Walk, "time" | "id"> {
  if (after !== undefined) {
    const [first, second] = after;
    if (!created) return typeof first === "string" ? { id: first } : {};
    return typeof first === "number"
      ? { time: first, ...(typeof second === "string" ? { id: second } : {}) }
      : {};
  }
  if (bound === undefined) return {};
  const [value, inclusive] =
    bound.kind === "eq"
      ? [bound.value, true]
      : order === "asc"
        ? [bound.lower, bound.lowerInclusive]
        : [bound.upper, bound.upperInclusive];
  if (inclusive === undefined) return {};
  if (!created) return typeof value === "string" ? { id: value } : {};
  if (typeof value !== "number" || !Number.isFinite(value)) return {};
  // A time with no id stands before every entry created then: ascending a walk past it reads
  // them, descending it reads below them.
  if (order === "asc") return { time: inclusive ? Math.ceil(value) : Math.floor(value) + 1 };
  return { time: inclusive ? Math.floor(value) + 1 : Math.ceil(value) };
}

/**
 * The store key a page's cursor names, `[time, id]` by creation time and `[id, time]` by id, or
 * `undefined` for any other text.
 */
function decodeKey(cursor: string, created: boolean): unknown[] | undefined {
  let parsed: unknown;
  try {
    parsed = JSON.parse(cursor);
  } catch {
    return undefined;
  }
  if (!Array.isArray(parsed) || parsed.length !== 2) return undefined;
  const [time, id]: unknown[] = created ? parsed : [parsed[1], parsed[0]];
  return typeof time === "number" && Number.isFinite(time) && typeof id === "string"
    ? parsed
    : undefined;
}

/** A file's `_storage` document (convex-backend `file_storage/virtual_table.rs`). */
function rendered(metadata: FileMetadata): StoredDoc {
  const { storageId, sha256, size, contentType, createdTime } = metadata;
  return {
    _id: storageId,
    _creationTime: createdTime,
    sha256: sha256Base64(sha256),
    size,
    ...(contentType === undefined ? {} : { contentType }),
  };
}

/** Convex's public job states (`SystemDataModel`) for the device's. */
const STATES: Readonly<Record<ScheduledJob["state"], string>> = {
  pending: "pending",
  running: "inProgress",
  complete: "success",
  failed: "failed",
  canceled: "canceled",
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
