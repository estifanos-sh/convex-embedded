import { EmbeddedDefinitionError } from "../lib/error";
import { record } from "../lib/record";
import type { Kind } from "../sequence/schema";
import type { Row } from "../../../../docs/spec/fields/lineage.yaml";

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

/** An id a value holds where its validator types `v.id`, with the tables that position may name. */
export interface IdReference {
  readonly path: string;
  readonly tables: readonly string[];
  readonly id: string;
}

/**
 * Where a validator, in Convex's exported JSON form, types `v.id`, compiled once per validator:
 * the subtrees a value's ids sit in. A union's members fold into one shape, and the `children` of
 * a node of a tree the schema declares hold nodes of its own shape ({@link Row}). The device's
 * Rust walk (`crates/storage/src/store/walk.rs`) is the same compile.
 */
export class Walk {
  static readonly #empty = new Walk();
  /** The tables an id at this position may name; empty where no id sits here. */
  readonly #tables: string[] = [];
  readonly #fields = new Map<string, Walk>();
  #items: Walk | undefined;
  #values: Walk | undefined;
  #children = false;

  private constructor() {}

  /** The walk `validator` declares beside a table's merge fields as one map. */
  static compile(validator: unknown, declared?: Kind): Walk {
    return Walk.#shape(validator, "", declared) ?? Walk.#empty;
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
        if (declared?.kind === "tree" && walk.#items !== undefined) walk.#items.#children = true;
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

  /** Every table an id anywhere in the field `name` of a document this walk compiles may name. */
  tables(name: string): ReadonlySet<string> {
    const found = new Set<string>();
    const seen = new Set<Walk>();
    const visit = (walk: Walk | undefined): void => {
      if (walk === undefined || seen.has(walk)) return;
      seen.add(walk);
      for (const table of walk.#tables) found.add(table);
      for (const child of walk.#fields.values()) visit(child);
      visit(walk.#items);
      visit(walk.#values);
    };
    visit(this.#fields.get(name));
    return found;
  }

  /** Whether the field `name` of a document this walk compiles may hold an id. */
  declares(name: string): boolean {
    return this.#fields.has(name);
  }

  /**
   * Each id `value` holds where this walk types one and `kept` admits, in path order. A path is
   * spelled only for an id kept: a walk that keeps none spells none.
   */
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
    for (const [name, child] of this.#fields) {
      if (!Object.hasOwn(object, name)) continue;
      trail.push(name);
      child.#visit(object[name], trail, found, kept);
      trail.pop();
    }
    const values = this.#values;
    if (values !== undefined) {
      for (const [key, child] of Object.entries(object)) {
        trail.push(key);
        values.#visit(child, trail, found, kept);
        trail.pop();
      }
    }
    if (!this.#children) return;
    const children = object.children;
    if (Array.isArray(children)) {
      trail.push("children");
      for (let index = 0; index < children.length; index += 1) {
        trail.push(index);
        this.#visit(children[index], trail, found, kept);
        trail.pop();
      }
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
