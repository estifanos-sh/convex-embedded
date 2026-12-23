/**
 * What Convex refuses of the application's `ctx.db`, in its words: convex-js's own checks of a
 * call's arguments, then convex-backend's of the ids, documents and index ranges they name
 * (get-convex/convex-backend 6f77d75). Each is a plain `Error` with no data, as every refusal of
 * Convex's own reaches a handler (`isolate/src/environment/helpers/promise.rs`).
 */
import { convexToJson, type Value } from "convex/values";

import { ApplicationError, EmbeddedInvariantError } from "../../src/lib/error";
import { valueText } from "../../src/client/shown";
import { LIMITS } from "../../src/lib/limits";
import { TableNumber } from "../../src/lib/table";
import type { Validator } from "./validator";

/** An index range's bound: the field, the comparison and its operand. */
interface Bound {
  readonly field: string;
  readonly op: "eq" | "gt" | "gte" | "lt" | "lte";
  readonly value: unknown;
}

const COMPARED = { eq: "==", gt: ">", gte: ">=", lt: "<", lte: "<=" } as const;
const quoted = (fields: readonly string[]): string =>
  `[${fields.map((field) => `"${field}"`).join(", ")}]`;

/** The words of a call's argument Convex cannot take (`with_argument_error`). */
const argument = (method: string, name: string, cause: string): ApplicationError =>
  new ApplicationError(`Invalid argument \`${name}\` for \`${method}\`: ${cause}`);

export class Refusals {
  /** `named`: the name the application calls the table a number is by. */
  constructor(private readonly named: (number: number) => string | undefined) {}

  /** convex-js's `validateArg`. */
  static given(this: void, value: unknown, at: number, name: string, method: string): void {
    if (value === undefined)
      throw new TypeError(`Must provide arg ${at} \`${name}\` to \`${method}\``);
  }

  /** The table of the hosted id `id`, or none where no table has its number. */
  readonly owner = (id: string): string | undefined => {
    const number = TableNumber.decode(id);
    return number === undefined ? undefined : this.named(number);
  };

  /** Why `id` does not decode, as convex-backend words it (`value/src/id_v6.rs`), or nothing. */
  static undecoded(this: void, id: unknown): string | undefined {
    if (typeof id !== "string")
      throw new EmbeddedInvariantError(`oracle store: an id that is ${typeof id}`);
    if (TableNumber.decode(id) !== undefined) return undefined;
    if (id.length < LIMITS.shortestId || id.length > LIMITS.longestId)
      return `Unable to decode ID: Invalid ID length ${id.length}`;
    if (!/^[0-9abcdefghjkmnpqrstvwxyz]*$/.test(id))
      return "Unable to decode ID: ID wasn't valid base32";
    throw new EmbeddedInvariantError(`oracle store: ${id} is an id of another version`);
  }

  /** A write's id, refused where it is no id of `named`, or of no table (`check_table_name`). */
  written(method: string, named: string | undefined, id: unknown): void {
    const undecoded = Refusals.undecoded(id);
    if (undecoded !== undefined) throw argument(method, "id", undecoded);
    const table = this.owner(String(id));
    if (table === undefined) throw argument(method, "id", `Table for ID "${String(id)}" not found`);
    Refusals.#named(method, named, table);
    if (table.startsWith("_"))
      throw new ApplicationError("System tables can only be accessed with db.system.");
  }

  /** A read's id: one of a table no longer there reads nothing, so it is no refusal. */
  read(named: string | undefined, id: unknown, system: boolean): void {
    const method = system ? "db.system.get" : "db.get";
    Refusals.given(id, 1, "id", "get");
    if (typeof id !== "string")
      throw new ApplicationError(
        `Invalid argument \`id\` for \`db.get\`, expected string but got '${typeof id}': ${String(id)}`,
      );
    const undecoded = Refusals.undecoded(id);
    if (undecoded !== undefined) throw argument(method, "id", undecoded);
    const table = this.owner(id);
    if (table === undefined) return;
    if (table.startsWith("_") !== system)
      throw new ApplicationError(
        system
          ? "User tables cannot be accessed with db.system."
          : "System tables can only be accessed with db.system.",
      );
    Refusals.#named(method, named, table);
  }

  static #named(this: void, method: string, named: string | undefined, table: string): void {
    if (named !== undefined && named !== table)
      throw argument(method, "id", `expected to be an Id<"${named}">, got Id<"${table}"> instead.`);
  }

  /** convex-js's `TableReader.query` and `normalizeId` of a table on the other side of
   * `db.system`. */
  static sided(this: void, table: string, system: boolean, method: string): void {
    if (table.startsWith("_") === system) return;
    throw new ApplicationError(
      `${system ? "User" : "System"} tables can only be accessed from db.${system ? "" : "system."}${method}().`,
    );
  }

  /** A write's value as convex-js serializes it, an object at the other side. */
  static value(this: void, method: string, value: unknown): void {
    const held: Value = Reflect.apply((given: Value) => given, undefined, [value]);
    const json = convexToJson(
      method === "db.patch" && typeof value === "object" && value !== null
        ? Object.fromEntries(Object.entries(value).map(([key, next]) => [key, next ?? null]))
        : held,
    );
    if (typeof json !== "object" || json === null || Array.isArray(json))
      throw argument(method, "value", "Value must be an Object");
  }

  /** `written` over the row `id` created at `created`, as `ResolvedDocument::new` takes it: a
   * system field it names holds the row's own. */
  static system(
    this: void,
    id: string,
    created: number,
    written: Readonly<Record<string, unknown>>,
  ): void {
    const { _id: named = id, _creationTime: at = created } = written;
    if (named !== id)
      throw new ApplicationError(
        `Provided document ID ${valueText(id)} doesn't match '_id' field ${valueText(named)}`,
      );
    if (at !== created)
      throw new ApplicationError(
        `Provided creation time ${created} doesn't match '_creationTime' field in ${valueText({ ...written, _id: id })}`,
      );
    const system = Object.keys(written)
      .filter((field) => field.startsWith("_") && field !== "_id" && field !== "_creationTime")
      .filter((field) => written[field] !== undefined)
      .sort();
    if (system.length > 0)
      throw new ApplicationError(
        `Document(value: ${valueText({ ...written, _id: id, _creationTime: created })}) isn't a valid document: ${system
          .map(
            (field) =>
              `Field '${field}' starts with an underscore, which is only allowed for system fields like '_id'`,
          )
          .join("\n ")}`,
      );
  }

  /** A document its table's schema refuses (`SchemaEnforcementError`). */
  static schema(
    this: void,
    table: string,
    validator: Validator,
    doc: Readonly<Record<string, unknown>>,
  ): void {
    const refused = validator.refusal(
      Object.fromEntries(Object.entries(doc).filter(([field]) => !field.startsWith("_"))),
    );
    if (refused !== undefined)
      throw new ApplicationError(
        `Failed to insert or update a document in table "${table}" because it does not match the schema: ${refused}`,
      );
  }

  /** An index range Convex compiles to no interval (`common/src/query.rs`, `IndexRange::split`
   * and `compile`): a bound given twice, on a second field, on one the index lacks, or past a gap
   * in its fields' order. */
  static range(
    this: void,
    index: string,
    indexed: readonly string[],
    bounds: readonly Bound[],
  ): void {
    const twice = (kind: string, { field, value }: Bound, compared: string): ApplicationError =>
      new ApplicationError(
        `Already defined ${kind} bound in index range. Can't add "${field}" ${compared} ${value === undefined ? "undefined" : valueText(value)}.`,
      );
    const equal = new Map<string, Bound>();
    let lower: Bound | undefined;
    let upper: Bound | undefined;
    for (const bound of bounds) {
      if (bound.op === "eq") {
        const held = equal.get(bound.field);
        if (held !== undefined) throw twice("equality", held, "==");
        equal.set(bound.field, bound);
        continue;
      }
      const below = bound.op === "lt" || bound.op === "lte";
      if ((below ? upper : lower) !== undefined)
        throw twice(below ? "upper" : "lower", bound, COMPARED[bound.op]);
      const first = lower ?? upper;
      if (first !== undefined && first.field !== bound.field)
        throw new ApplicationError(
          `Upper and lower bounds in \`range\` can only be applied to a single index field. This query against index ${index} attempted to set a range bound on both "${first.field}" and "${bound.field}". Consider using \`filter\` instead. See https://docs.convex.dev/using/indexes for more info.`,
        );
      if (below) upper = bound;
      else lower = bound;
    }
    const ranged = (lower ?? upper)?.field;
    const both = ranged === undefined ? undefined : equal.get(ranged);
    if (both !== undefined) throw twice("inequality", both, "==");
    const ranks = new Map([...indexed, "_id"].map((field, rank) => [field, rank]));
    const used = [...equal.keys()].sort();
    for (const field of ranged === undefined ? used : [...used, ranged])
      if (!ranks.has(field))
        throw new ApplicationError(
          `The index range included a comparison with "${field}", but ${index} with fields ${quoted(indexed)} doesn't index this field. For more information see https://docs.convex.dev/using/indexes.`,
        );
    used.sort((a, b) => (ranks.get(a) ?? 0) - (ranks.get(b) ?? 0));
    if (ranged !== undefined) used.push(ranged);
    const wrong = used.find((field, at) => ranks.get(field) !== at);
    if (wrong !== undefined)
      throw new ApplicationError(
        `Tried to query index ${index} but the query didn't use the index fields in order.\nIndex fields: ${quoted(indexed)}\nQuery fields: ${quoted(used)}\nFirst incorrect field: "${wrong}"\nFor more information see https://docs.convex.dev/using/indexes.`,
      );
  }
}
