import { EmbeddedDefinitionError } from "../lib/error";
import { record } from "../lib/record";

const TERMINAL = new Set([
  "any",
  "bigint",
  "boolean",
  "bytes",
  "commitTs",
  "literal",
  "null",
  "number",
  "string",
]);

/** An id a value holds where its validator types `v.id`, with the tables that position may name. */
export interface IdReference {
  readonly path: string;
  readonly tables: readonly string[];
  readonly id: string;
}

/**
 * Where a validator, in Convex's exported JSON form, types `v.id`, compiled once per validator:
 * the subtrees a value's ids sit in. A union's members fold into one shape, and a tree node's
 * undeclared `children` hold nodes of its own shape. The device's Rust walk
 * (`crates/storage/src/store/walk.rs`) is the same compile, held to it by the id-walk parity
 * harness.
 */
export class Walk {
  static readonly #empty = new Walk();
  /** The tables an id at this position may name; empty where no id sits here. */
  readonly #tables: string[] = [];
  readonly #fields = new Map<string, Walk>();
  #items: Walk | undefined;
  #values: Walk | undefined;
  /** An object validator that declares no `children`. */
  #children = false;

  private constructor() {}

  /** The walk `validator` declares; one that types no id finds none. */
  static compile(validator: unknown): Walk {
    return Walk.#shape(validator, "") ?? Walk.#empty;
  }

  static #shape(validator: unknown, path: string): Walk | undefined {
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
        for (const [name, field] of Object.entries(fields)) {
          const child = Walk.#shape(record(field)?.fieldType, `${path}/${pointerPart(name)}`);
          if (child !== undefined) walk.#fields.set(name, child);
        }
        walk.#children = !Object.hasOwn(fields, "children");
        break;
      }
      case "array":
        walk.#items = Walk.#shape(shape.value, `${path}/*`);
        break;
      case "record":
        if (declaresId(shape.keys, path)) {
          throw fault("a v.record whose keys are v.id, which no seam can translate", path);
        }
        walk.#values = Walk.#shape(record(shape.values)?.fieldType, `${path}/*`);
        break;
      case "union":
        for (const member of Array.isArray(shape.value) ? shape.value : []) {
          const compiled = Walk.#shape(member, path);
          if (compiled !== undefined) walk.#merge(compiled);
        }
        break;
      default:
        if (TERMINAL.has(kind)) return undefined;
        throw fault(`an unclassified validator kind ${JSON.stringify(kind)}`, path);
    }
    return walk.#found ? walk : undefined;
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
    this.#children ||= other.#children;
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

  /** Each id `value` holds where this walk types one, in path order. */
  references(value: unknown): IdReference[] {
    const found: IdReference[] = [];
    this.#visit(value, "", found);
    return found.sort((left, right) => left.path.localeCompare(right.path));
  }

  #visit(value: unknown, path: string, found: IdReference[]): void {
    if (typeof value === "string") {
      if (this.#tables.length > 0) found.push({ path, tables: this.#tables, id: value });
      return;
    }
    if (Array.isArray(value)) {
      const items = this.#items;
      if (items !== undefined) {
        value.forEach((item, index) => items.#visit(item, `${path}/${index}`, found));
      }
      return;
    }
    const object = record(value);
    if (object === undefined) return;
    for (const [name, child] of this.#fields) {
      if (Object.hasOwn(object, name)) {
        child.#visit(object[name], `${path}/${pointerPart(name)}`, found);
      }
    }
    const values = this.#values;
    if (values !== undefined) {
      for (const [key, child] of Object.entries(object)) {
        values.#visit(child, `${path}/${pointerPart(key)}`, found);
      }
    }
    const children = object.children;
    if (this.#children && !this.#fields.has("children") && Array.isArray(children)) {
      children.forEach((node, index) => this.#visit(node, `${path}/children/${index}`, found));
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
