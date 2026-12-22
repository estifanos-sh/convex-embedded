import { record } from "../../lib/record";
import { required } from "./expression";
import { captured } from "./values";
import { Op, type Port } from "./port";
import type { Turn } from "./turn";
import { QueryInitializer } from "./query";
import type { Serial } from "../../../../../docs/spec/mutations/nested.yaml";
import type { Surfaced } from "../../../../../docs/spec/runtime/shim.yaml";

/** {@link Surfaced} */
export class Database {
  /** {@link Surfaced} */
  readonly system: Database | undefined;

  /** {@link Surfaced} */
  constructor(
    protected readonly port: Turn,
    protected readonly isSystem = false,
  ) {
    this.system = isSystem ? undefined : new Database(port, true);
  }

  async get(first: unknown, second?: unknown): Promise<unknown> {
    const [table, id] = second !== undefined ? [first, second] : [undefined, first];
    return await read(this.port, this.isSystem, table, id);
  }

  query(tableName: string): QueryInitializer {
    return new Table(this.port, tableName, this.isSystem).query();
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
    return new Table(this.port, tableName, this.isSystem);
  }

  /** {@link Surfaced} */
  private readonly reads = {
    get: (first: unknown, second?: unknown) => this.get(first, second),
    query: (tableName: string) => this.query(tableName),
    normalizeId: (tableName: string, id: string) => this.normalizeId(tableName, id),
    table: (tableName: string) => this.table(tableName),
  };

  /** {@link Surfaced} */
  surface(): Record<string, unknown> {
    const { get, query, normalizeId, table } = this.reads;
    return this.system === undefined
      ? { get, query, normalizeId, table }
      : { get, query, normalizeId, system: this.system.surface(), table };
  }
}

/** {@link Surfaced} */
async function read(port: Turn, system: boolean, table: unknown, id: unknown): Promise<unknown> {
  required(id, 1, "get", "id");
  if (typeof id !== "string") {
    throw new Error(
      `Invalid argument \`id\` for \`db.get\`, expected string but got '${typeof id}': ${String(id)}`,
    );
  }
  const answer = record(await port.read(Op.get, { id, table, system }));
  port.hand(answer, "row");
  return answer?.row ?? null;
}

/** {@link Surfaced} */
export class Writer extends Database {
  readonly vars: { commitTs: unknown };

  constructor(port: Turn, commitTs: unknown) {
    super(port, false);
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
    return new TableWriter(this.port, tableName, false);
  }

  private readonly writes = {
    insert: (table: string, value: unknown) => this.insert(table, value),
    patch: (first: unknown, second: unknown, third?: unknown) => this.patch(first, second, third),
    replace: (first: unknown, second: unknown, third?: unknown) =>
      this.replace(first, second, third),
    delete: (first: unknown, second?: unknown) => this.delete(first, second),
    table: (tableName: string) => this.table(tableName),
  };

  /** {@link Surfaced} */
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

/** {@link Surfaced} */
export class Table {
  constructor(
    protected readonly port: Turn,
    protected readonly tableName: string,
    protected readonly isSystem: boolean,
  ) {}

  async get(id: unknown): Promise<unknown> {
    return await read(this.port, this.isSystem, this.tableName, id);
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
    return new QueryInitializer(this.port, this.tableName);
  }
}

/** {@link Surfaced} */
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

/** {@link Serial} */
async function insert(port: Port, table: string, value: unknown): Promise<unknown> {
  if (table.startsWith("_")) {
    throw new Error("System tables (prefixed with `_`) are read-only.");
  }
  required(table, 1, "insert", "table");
  required(value, 2, "insert", "value");
  return await port.write(Op.insert, { table, value: captured(value) });
}

/** {@link Surfaced} {@link Serial} */
async function patch(port: Port, table: unknown, id: unknown, value: unknown): Promise<void> {
  required(id, 1, "patch", "id");
  required(value, 2, "patch", "value");
  const unset: string[] = [];
  const row = captured(id);
  const taken = captured(value, "kept");
  if (typeof taken === "object" && taken !== null && !Array.isArray(taken)) {
    for (const [name, field] of Object.entries(taken)) if (field === undefined) unset.push(name);
  }
  await port.write(Op.patch, { id: row, table, value: taken, unset });
}

/** {@link Serial} */
async function replace(port: Port, table: unknown, id: unknown, value: unknown): Promise<void> {
  required(id, 1, "replace", "id");
  required(value, 2, "replace", "value");
  await port.write(Op.replace, { id: captured(id), table, value: captured(value) });
}

async function remove(port: Port, table: unknown, id: unknown): Promise<void> {
  required(id, 1, "delete", "id");
  await port.write(Op.delete, { id, table });
}
