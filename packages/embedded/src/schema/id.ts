import { EmbeddedDefinitionError } from "../lib/error";
import { record } from "../lib/record";
import type { Kind } from "../sequence/schema";
import type { Filed, Row } from "../../../../docs/spec/fields/lineage.yaml";
import type { Walked } from "../../../../docs/spec/runtime/schema.yaml";

const TERMINAL = new Set([
  "any",
  "bigint",
  "boolean",
  "bytes",
  "commitTs",
  "function",
  "literal",
  "null",
  "number",
  "string",
]);

/** {@link Walked} */
export interface IdReference {
  readonly path: string;
  readonly tables: readonly string[];
  readonly id: string;
}

/** {@link Walked} {@link Row} */
export class Walk {
  static readonly #empty = new Walk();
  /** {@link Walked} */
  readonly #tables: string[] = [];
  readonly #fields = new Map<string, Walk>();
  #items: Walk | undefined;
  #values: Walk | undefined;

  private constructor() {}

  /** {@link Walked} */
  static compile(validator: unknown, declared?: Kind): Walk {
    return Walk.#shape(validator, "", declared) ?? Walk.#empty;
  }

  /** {@link Filed} */
  static tables(this: void, validator: unknown, only?: ReadonlyMap<string, unknown>): string[] {
    const shape = record(validator);
    switch (shape?.type) {
      case "id":
        return typeof shape.tableName === "string" ? [shape.tableName] : [];
      case "object":
        return Object.entries(record(shape.value) ?? {}).flatMap(([name, field]) =>
          only?.has(name) === false ? [] : Walk.tables(record(field)?.fieldType),
        );
      case "array":
        return Walk.tables(shape.value);
      case "record":
        return Walk.tables(record(shape.values)?.fieldType);
      case "union":
        return (Array.isArray(shape.value) ? shape.value : []).flatMap((member) =>
          Walk.tables(member, only),
        );
      default:
        return [];
    }
  }

  static #shape(validator: unknown, path: string, declared: Kind | undefined): Walk | undefined {
    const shape = record(validator);
    if (shape === undefined) return undefined;
    const kind = shape.type;
    if (typeof kind !== "string") throw fault("a validator naming no kind", path);
    const walk = new Walk();
    switch (kind) {
      case "id": {
        const table = shape.tableName;
        if (typeof table !== "string" || table === "") {
          throw fault("a v.id validator naming no table", path);
        }
        walk.#tables.push(table);
        break;
      }
      case "object": {
        const fields = record(shape.value) ?? {};
        const keys = declared?.kind === "map" ? new Map(declared.fields) : undefined;
        for (const [name, field] of Object.entries(fields)) {
          const at = `${path}/${pointerPart(name)}`;
          const child = Walk.#shape(record(field)?.fieldType, at, keys?.get(name));
          if (child !== undefined) walk.#fields.set(name, child);
        }
        break;
      }
      case "array": {
        const item =
          declared?.kind === "list" || declared?.kind === "tree" ? declared.item : undefined;
        walk.#items = Walk.#shape(shape.value, `${path}/*`, item);
        break;
      }
      case "record":
        if (declaresId(shape.keys, path)) {
          throw fault("a v.record whose keys are v.id, which no seam can translate", path);
        }
        walk.#values = Walk.#shape(record(shape.values)?.fieldType, `${path}/*`, undefined);
        break;
      case "union":
        for (const member of Array.isArray(shape.value) ? shape.value : []) {
          const compiled = Walk.#shape(member, path, declared);
          if (compiled !== undefined) walk.#merge(compiled);
        }
        break;
      default:
        if (TERMINAL.has(kind)) return undefined;
        throw fault(`an unclassified validator kind ${JSON.stringify(kind)}`, path);
    }
    return walk.#found ? walk : undefined;
  }

  /** docs/spec/fields/lineage.yaml, Inline */
  names(field: string): boolean {
    return this.#fields.has(field) || this.#values !== undefined;
  }

  /** docs/spec/fields/lineage.yaml, Inline */
  table(field: string): string | undefined {
    const child = this.#fields.get(field);
    if (
      child === undefined ||
      this.#values !== undefined ||
      child.#fields.size > 0 ||
      child.#items !== undefined ||
      child.#values !== undefined ||
      child.#tables.length !== 1
    )
      return undefined;
    return child.#tables[0];
  }

  get #found(): boolean {
    return (
      this.#tables.length > 0 ||
      this.#fields.size > 0 ||
      this.#items !== undefined ||
      this.#values !== undefined
    );
  }

  #merge(other: Walk): void {
    for (const table of other.#tables) if (!this.#tables.includes(table)) this.#tables.push(table);
    for (const [name, child] of other.#fields) {
      const held = this.#fields.get(name);
      if (held === undefined) this.#fields.set(name, child);
      else held.#merge(child);
    }
    if (other.#items !== undefined) {
      if (this.#items === undefined) this.#items = other.#items;
      else this.#items.#merge(other.#items);
    }
    if (other.#values !== undefined) {
      if (this.#values === undefined) this.#values = other.#values;
      else this.#values.#merge(other.#values);
    }
  }

  /** {@link Walked} */
  declares(name: string): boolean {
    return this.#fields.has(name);
  }

  /** {@link Walked} */
  only(table: string): Walk | undefined {
    const walk = new Walk();
    if (this.#tables.includes(table)) walk.#tables.push(table);
    for (const [name, child] of this.#fields) {
      const kept = child.only(table);
      if (kept !== undefined) walk.#fields.set(name, kept);
    }
    walk.#items = this.#items?.only(table);
    walk.#values = this.#values?.only(table);
    return walk.#found ? walk : undefined;
  }

  /** {@link Walked} */
  references(value: unknown, kept: (id: string) => boolean = () => true): IdReference[] {
    const found: IdReference[] = [];
    this.#visit(value, [], found, kept);
    return found.sort((left, right) => left.path.localeCompare(right.path));
  }

  #visit(
    value: unknown,
    trail: (string | number)[],
    found: IdReference[],
    kept: (id: string) => boolean,
  ): void {
    if (typeof value === "string") {
      if (this.#tables.length > 0 && kept(value)) {
        const path = trail.map((step) => `/${typeof step === "number" ? step : pointerPart(step)}`);
        found.push({ path: path.join(""), tables: this.#tables, id: value });
      }
      return;
    }
    if (Array.isArray(value)) {
      const items = this.#items;
      if (items !== undefined) {
        for (let index = 0; index < value.length; index += 1) {
          trail.push(index);
          items.#visit(value[index], trail, found, kept);
          trail.pop();
        }
      }
      return;
    }
    const object = record(value);
    if (object === undefined) return;
    const values = this.#values;
    for (const name of Object.keys(object)) {
      const child = this.#fields.get(name);
      if (child === undefined && values === undefined) continue;
      trail.push(name);
      if (child !== undefined) child.#visit(object[name], trail, found, kept);
      if (values !== undefined) values.#visit(object[name], trail, found, kept);
      trail.pop();
    }
  }
}

function declaresId(validator: unknown, path: string): boolean {
  const shape = record(validator);
  const kind = shape?.type;
  if (kind === "id") return true;
  if (shape !== undefined && kind === "union") {
    return (Array.isArray(shape.value) ? shape.value : []).some((member) =>
      declaresId(member, path),
    );
  }
  if (typeof kind === "string" && TERMINAL.has(kind)) return false;
  throw fault(`a v.record key validator of kind ${JSON.stringify(kind)}`, path);
}

function fault(what: string, path: string): EmbeddedDefinitionError {
  return new EmbeddedDefinitionError(`id seam: ${what} at ${path === "" ? "/" : path}`);
}

export function pointerPart(value: string): string {
  return value.replaceAll("~", "~0").replaceAll("/", "~1");
}
