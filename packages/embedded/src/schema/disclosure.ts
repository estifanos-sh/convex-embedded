import { EmbeddedDefinitionError, EmbeddedInvalidArgumentError } from "../lib/error";
import { record } from "../lib/record";

export type DisclosureMap = Readonly<Record<string, readonly string[]>>;

export function checkedDisclosure(
  disclosure: DisclosureMap | undefined,
  fields: ReadonlyMap<string, ReadonlyMap<string, unknown>>,
): DisclosureMap | undefined {
  if (disclosure === undefined) return undefined;
  const checked: Record<string, readonly string[]> = {};
  for (const table of Object.keys(disclosure).sort()) {
    const declared = fields.get(table);
    if (declared === undefined) {
      throw new EmbeddedDefinitionError(`Unknown replicated table in merge disclosure: ${table}.`);
    }
    const selected = new Set<string>();
    for (const field of disclosure[table] ?? []) {
      if (!declared.has(field)) {
        throw new EmbeddedDefinitionError(
          `Unknown merge field in merge disclosure: ${table}.${field}.`,
        );
      }
      selected.add(field);
    }
    checked[table] = [...selected].sort();
  }
  return checked;
}

export function disclosedFields(
  disclosure: DisclosureMap | undefined,
  table: string,
  allFields: readonly string[],
): string[] {
  return disclosure === undefined ? [...allFields] : [...(disclosure[table] ?? [])];
}

/** Drops an undisclosed merge field from a device overlay; every other key survives. */
export function omitHiddenFields(
  fields: Record<string, unknown> | undefined,
  mergeFields: readonly string[],
  selectedFields: readonly string[],
): Record<string, unknown> | undefined {
  if (fields === undefined || mergeFields.length === 0) return fields;
  const selected = new Set(selectedFields);
  const hidden = mergeFields.filter((field) => !hasSelectedDescendant(field, selected));
  if (hidden.length === 0) return fields;
  const dropped = new Set(hidden);
  const kept: Record<string, unknown> = {};
  for (const [field, value] of Object.entries(fields)) {
    if (!dropped.has(field)) {
      Object.defineProperty(kept, field, {
        value,
        writable: true,
        enumerable: true,
        configurable: true,
      });
    }
  }
  return kept;
}

export function guardDisclosure<T extends Record<string, unknown>>(
  table: string,
  value: T,
  allFields: readonly string[],
  selectedFields: readonly string[],
): T {
  if (!hidesMergeFields(allFields, selectedFields)) return value;
  const mergeFields = new Set(allFields);
  // Guarding only removes keys; the values that stay keep their types.
  return guardObject(table, value, "", mergeFields, new Set(selectedFields)) as T;
}

/** Whether {@link guardDisclosure} filters keys, which makes its result unfreezable. */
export function hidesMergeFields(
  mergeFields: readonly string[],
  selectedFields: readonly string[],
): boolean {
  if (mergeFields.length !== selectedFields.length) return true;
  const selected = new Set(selectedFields);
  return mergeFields.some((field) => !selected.has(field));
}

function guardObject(
  table: string,
  value: Record<string, unknown>,
  path: string,
  mergeFields: ReadonlySet<string>,
  selectedFields: ReadonlySet<string>,
): Record<string, unknown> {
  return new Proxy(value, {
    get(target, property, receiver) {
      if (typeof property !== "string") return Reflect.get(target, property, receiver);
      const childPath = path === "" ? property : `${path}.${property}`;
      assertAllowed(table, childPath, mergeFields, selectedFields);
      const child = Reflect.get(target, property, receiver);
      return nestedValue(table, child, childPath, mergeFields, selectedFields);
    },
    has(target, property) {
      if (typeof property === "string") {
        const childPath = path === "" ? property : `${path}.${property}`;
        assertAllowed(table, childPath, mergeFields, selectedFields);
      }
      return Reflect.has(target, property);
    },
    ownKeys(target) {
      return Reflect.ownKeys(target).filter((property) => {
        if (typeof property !== "string") return true;
        const childPath = path === "" ? property : `${path}.${property}`;
        return !hidden(childPath, mergeFields, selectedFields);
      });
    },
    getOwnPropertyDescriptor(target, property) {
      if (typeof property === "string") {
        const childPath = path === "" ? property : `${path}.${property}`;
        assertAllowed(table, childPath, mergeFields, selectedFields);
      }
      return Reflect.getOwnPropertyDescriptor(target, property);
    },
  });
}

function nestedValue(
  table: string,
  value: unknown,
  path: string,
  mergeFields: ReadonlySet<string>,
  selectedFields: ReadonlySet<string>,
): unknown {
  if (!hasMergeDescendant(path, mergeFields)) return value;
  const fields = record(value);
  return fields === undefined
    ? value
    : guardObject(table, fields, path, mergeFields, selectedFields);
}

function assertAllowed(
  table: string,
  path: string,
  mergeFields: ReadonlySet<string>,
  selectedFields: ReadonlySet<string>,
): void {
  if (hidden(path, mergeFields, selectedFields)) {
    throw new EmbeddedInvalidArgumentError(
      `merge field ${table}.${path} was not disclosed to this query.`,
    );
  }
}

function hidden(
  path: string,
  mergeFields: ReadonlySet<string>,
  selectedFields: ReadonlySet<string>,
): boolean {
  return mergeFields.has(path) && !hasSelectedDescendant(path, selectedFields);
}

function hasSelectedDescendant(path: string, selectedFields: ReadonlySet<string>): boolean {
  for (const selected of selectedFields) {
    if (selected === path || selected.startsWith(`${path}.`)) return true;
  }
  return false;
}

function hasMergeDescendant(path: string, mergeFields: ReadonlySet<string>): boolean {
  for (const field of mergeFields) {
    if (field === path || field.startsWith(`${path}.`)) return true;
  }
  return false;
}
