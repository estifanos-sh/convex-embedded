import { record } from "../../lib/record";
import { required } from "./expression";
import { checked } from "./values";
import { Op, type Port } from "./port";
import type { Disclosing } from "./disclosing";
import { Disclosing as Disclose } from "./disclosing";
import { QueryInitializer } from "./query";

/**
 * `ctx.db` as Convex's `setupReader` and `setupWriter` build it (`convex/server/impl/
 * database_impl.ts`, convex 1.47, Apache-2.0), with their texts and both call shapes: `get(id)` and
 * `get(table, id)`, and the same for `patch`, `replace` and `delete`. A handler receives
 * `surface()`: Convex's `ctx.db` is a plain object of functions, which an application may spread
 * or wrap, so it gets one too, its keys in Convex's order.
 */
export class Database {
  /** `ctx.db.system`: the same reader over the system tables. */
  readonly system: Database | undefined;

  /**
   * `disclosing` answers the disclosure of the run under way, so one reader serves every run and
   * none makes a reader of its own: a reader holds the functions its surfaces share, which hold it.
   */
  constructor(
    protected readonly port: Port,
    protected readonly isSystem = false,
    protected readonly disclosing: () => Disclosing | undefined = undisclosed,
  ) {
    this.system = isSystem ? undefined : new Database(port, true);
  }

  async get(first: unknown, second?: unknown): Promise<unknown> {
    const [table, id] = second !== undefined ? [first, second] : [undefined, first];
    return await read(this.port, this.isSystem, this.disclosing(), table, id);
  }

  query(tableName: string): QueryInitializer {
    return new Table(this.port, tableName, this.isSystem, this.disclosing()).query();
  }

  normalizeId(tableName: string, id: string): unknown {
    required(tableName, 1, "normalizeId", "tableName");
    required(id, 2, "normalizeId", "id");
    const accessingSystemTable = tableName.startsWith("_");
    if (accessingSystemTable !== this.isSystem) {
      throw new Error(
        `${accessingSystemTable ? "System" : "User"} tables can only be accessed from db.${
          this.isSystem ? "" : "system."
        }normalizeId().`,
      );
    }
    return this.port.sync(Op.normalize, { table: tableName, id });
  }

  table(tableName: string): Table {
    return new Table(this.port, tableName, this.isSystem, this.disclosing());
  }

  /** The functions a surface holds, made once: a run's `ctx.db` is a new object of them. */
  private readonly reads = {
    get: (first: unknown, second?: unknown) => this.get(first, second),
    query: (tableName: string) => this.query(tableName),
    normalizeId: (tableName: string, id: string) => this.normalizeId(tableName, id),
    table: (tableName: string) => this.table(tableName),
  };

  /** `ctx.db` (and `ctx.db.system`) as Convex shapes it: `get`, `query`, `normalizeId`, `system`, `table`. */
  surface(): Record<string, unknown> {
    const { get, query, normalizeId, table } = this.reads;
    return this.system === undefined
      ? { get, query, normalizeId, table }
      : { get, query, normalizeId, system: this.system.surface(), table };
  }
}

const undisclosed = (): Disclosing | undefined => undefined;

/** `db.get`: the row `id` names, of `table` when given, its collaborative fields disclosed. */
async function read(
  port: Port,
  system: boolean,
  disclosing: Disclosing | undefined,
  table: unknown,
  id: unknown,
): Promise<unknown> {
  required(id, 1, "get", "id");
  if (typeof id !== "string") {
    throw new Error(
      `Invalid argument \`id\` for \`db.get\`, expected string but got '${typeof id}': ${String(id)}`,
    );
  }
  const answer = record(await port.read(Op.get, { id, table, system }));
  const row = answer?.row ?? null;
  const disclosed = typeof table === "string" ? table : Disclose.table(id);
  if (disclosing === undefined || row === null || disclosed === undefined) return row;
  return disclosing.rows(disclosed, [row], answer?.unbuilt)[0];
}

/** `ctx.db` in a mutation: the reader and its writes. */
export class Writer extends Database {
  readonly vars: { commitTs: unknown };

  constructor(port: Port, commitTs: unknown) {
    super(port);
    this.vars = { commitTs };
  }

  async insert(table: string, value: unknown): Promise<unknown> {
    return await insert(this.port, table, value);
  }

  async patch(first: unknown, second: unknown, third?: unknown): Promise<void> {
    if (third !== undefined) await patch(this.port, first, second, third);
    else await patch(this.port, undefined, first, second);
  }

  async replace(first: unknown, second: unknown, third?: unknown): Promise<void> {
    if (third !== undefined) await replace(this.port, first, second, third);
    else await replace(this.port, undefined, first, second);
  }

  async delete(first: unknown, second?: unknown): Promise<void> {
    if (second !== undefined) await remove(this.port, first, second);
    else await remove(this.port, undefined, first);
  }

  override table(tableName: string): TableWriter {
    return new TableWriter(this.port, tableName, false, this.disclosing());
  }

  private readonly writes = {
    insert: (table: string, value: unknown) => this.insert(table, value),
    patch: (first: unknown, second: unknown, third?: unknown) => this.patch(first, second, third),
    replace: (first: unknown, second: unknown, third?: unknown) =>
      this.replace(first, second, third),
    delete: (first: unknown, second?: unknown) => this.delete(first, second),
    table: (tableName: string) => this.table(tableName),
  };

  /** `ctx.db` in a mutation, as Convex shapes it. */
  override surface(): Record<string, unknown> {
    const { get, query, normalizeId, system } = super.surface();
    const { insert, patch, replace, table } = this.writes;
    return {
      get,
      query,
      normalizeId,
      system,
      insert,
      patch,
      replace,
      delete: this.writes.delete,
      table,
      vars: { commitTs: this.vars.commitTs },
    };
  }
}

/** `ctx.db.table(name)`: the table's reads. */
export class Table {
  constructor(
    protected readonly port: Port,
    protected readonly tableName: string,
    protected readonly isSystem: boolean,
    protected readonly disclosing: Disclosing | undefined = undefined,
  ) {}

  async get(id: unknown): Promise<unknown> {
    return await read(this.port, this.isSystem, this.disclosing, this.tableName, id);
  }

  query(): QueryInitializer {
    const accessingSystemTable = this.tableName.startsWith("_");
    if (accessingSystemTable !== this.isSystem) {
      throw new Error(
        `${accessingSystemTable ? "System" : "User"} tables can only be accessed from db.${
          this.isSystem ? "" : "system."
        }query().`,
      );
    }
    return new QueryInitializer(this.port, this.tableName, this.disclosing);
  }
}

/** `ctx.db.table(name)` in a mutation: the table's reads and writes. */
export class TableWriter extends Table {
  async insert(value: unknown): Promise<unknown> {
    return await insert(this.port, this.tableName, value);
  }

  async patch(id: unknown, value: unknown): Promise<void> {
    await patch(this.port, this.tableName, id, value);
  }

  async replace(id: unknown, value: unknown): Promise<void> {
    await replace(this.port, this.tableName, id, value);
  }

  async delete(id: unknown): Promise<void> {
    await remove(this.port, this.tableName, id);
  }
}

async function insert(port: Port, table: string, value: unknown): Promise<unknown> {
  if (table.startsWith("_")) {
    throw new Error("System tables (prefixed with `_`) are read-only.");
  }
  required(table, 1, "insert", "table");
  required(value, 2, "insert", "value");
  return await checked(value, () => port.write(Op.insert, { table, value }));
}

/**
 * A patch's value carries `undefined` for each top-level field it removes, which Convex sends as
 * `$undefined` and the value encoding cannot hold: those names travel as `unset`.
 */
async function patch(port: Port, table: unknown, id: unknown, value: unknown): Promise<void> {
  required(id, 1, "patch", "id");
  required(value, 2, "patch", "value");
  const unset: string[] = [];
  if (typeof value === "object" && value !== null && !Array.isArray(value)) {
    for (const [name, field] of Object.entries(value)) if (field === undefined) unset.push(name);
  }
  await checked(value, () => port.write(Op.patch, { id, table, value, unset }));
}

async function replace(port: Port, table: unknown, id: unknown, value: unknown): Promise<void> {
  required(id, 1, "replace", "id");
  required(value, 2, "replace", "value");
  await checked(value, () => port.write(Op.replace, { id, table, value }));
}

async function remove(port: Port, table: unknown, id: unknown): Promise<void> {
  required(id, 1, "delete", "id");
  await port.write(Op.delete, { id, table });
}
