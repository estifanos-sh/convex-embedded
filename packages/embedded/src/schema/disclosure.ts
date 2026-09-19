export type DisclosureMap = Readonly<Record<string, readonly string[]>>;

export function normalizeDisclosure(
  disclosure: DisclosureMap | undefined,
  fields: ReadonlyMap<string, ReadonlyMap<string, unknown>>,
): DisclosureMap | undefined {
  if (disclosure === undefined) return undefined;
  const normalized: Record<string, readonly string[]> = {};
  for (const table of Object.keys(disclosure).sort()) {
    const declared = fields.get(table);
    if (declared === undefined) {
      throw new Error(`Unknown replicated table in crdt disclosure: ${table}.`);
    }
    const selected = new Set<string>();
    for (const field of disclosure[table] ?? []) {
      if (!declared.has(field)) {
        throw new Error(`Unknown CRDT field in crdt disclosure: ${table}.${field}.`);
      }
      selected.add(field);
    }
    normalized[table] = [...selected].sort();
  }
  return normalized;
}

export function disclosedFields(
  disclosure: DisclosureMap | undefined,
  table: string,
  allFields: readonly string[],
): string[] {
  return disclosure === undefined ? [...allFields] : [...(disclosure[table] ?? [])];
}

/** Drops an undisclosed CRDT field from a device overlay; every other key survives. */
export function omitHiddenFields(
  fields: Record<string, unknown> | undefined,
  crdtFields: readonly string[],
  selectedFields: readonly string[],
): Record<string, unknown> | undefined {
  if (fields === undefined || crdtFields.length === 0) return fields;
  const selected = new Set(selectedFields);
  const hidden = crdtFields.filter((field) => !hasSelectedDescendant(field, selected));
  if (hidden.length === 0) return fields;
  const dropped = new Set(hidden);
  const kept: Record<string, unknown> = {};
  for (const [field, value] of Object.entries(fields)) {
    if (!dropped.has(field)) kept[field] = value;
  }
  return kept;
}

export function guardDisclosure<T extends Record<string, unknown>>(
  table: string,
  value: T,
  allFields: readonly string[],
  selectedFields: readonly string[],
): T {
  if (!hidesCrdtFields(allFields, selectedFields)) return value;
  const crdtFields = new Set(allFields);
  // Guarding only removes keys; the values that stay keep their types.
  return guardObject(table, value, "", crdtFields, new Set(selectedFields)) as T;
}

/** Whether {@link guardDisclosure} filters keys, which makes its result unfreezable. */
export function hidesCrdtFields(
  crdtFields: readonly string[],
  selectedFields: readonly string[],
): boolean {
  if (crdtFields.length !== selectedFields.length) return true;
  const selected = new Set(selectedFields);
  return crdtFields.some((field) => !selected.has(field));
}

function guardObject(
  table: string,
  value: Record<string, unknown>,
  path: string,
  crdtFields: ReadonlySet<string>,
  selectedFields: ReadonlySet<string>,
): Record<string, unknown> {
  return new Proxy(value, {
    get(target, property, receiver) {
      if (typeof property !== "string") return Reflect.get(target, property, receiver);
      const childPath = path === "" ? property : `${path}.${property}`;
      assertAllowed(table, childPath, crdtFields, selectedFields);
      const child = Reflect.get(target, property, receiver);
      return nestedValue(table, child, childPath, crdtFields, selectedFields);
    },
    has(target, property) {
      if (typeof property === "string") {
        const childPath = path === "" ? property : `${path}.${property}`;
        assertAllowed(table, childPath, crdtFields, selectedFields);
      }
      return Reflect.has(target, property);
    },
    ownKeys(target) {
      return Reflect.ownKeys(target).filter((property) => {
        if (typeof property !== "string") return true;
        const childPath = path === "" ? property : `${path}.${property}`;
        return !isHidden(childPath, crdtFields, selectedFields);
      });
    },
    getOwnPropertyDescriptor(target, property) {
      if (typeof property === "string") {
        const childPath = path === "" ? property : `${path}.${property}`;
        assertAllowed(table, childPath, crdtFields, selectedFields);
      }
      return Reflect.getOwnPropertyDescriptor(target, property);
    },
  });
}

function nestedValue(
  table: string,
  value: unknown,
  path: string,
  crdtFields: ReadonlySet<string>,
  selectedFields: ReadonlySet<string>,
): unknown {
  if (!hasCrdtDescendant(path, crdtFields)) return value;
  if (value === null || typeof value !== "object" || Array.isArray(value)) return value;
  return guardObject(table, value as Record<string, unknown>, path, crdtFields, selectedFields);
}

function assertAllowed(
  table: string,
  path: string,
  crdtFields: ReadonlySet<string>,
  selectedFields: ReadonlySet<string>,
): void {
  if (isHidden(path, crdtFields, selectedFields)) {
    throw new Error(`CRDT field ${table}.${path} was not disclosed to this query.`);
  }
}

function isHidden(
  path: string,
  crdtFields: ReadonlySet<string>,
  selectedFields: ReadonlySet<string>,
): boolean {
  return crdtFields.has(path) && !hasSelectedDescendant(path, selectedFields);
}

function hasSelectedDescendant(path: string, selectedFields: ReadonlySet<string>): boolean {
  for (const selected of selectedFields) {
    if (selected === path || selected.startsWith(`${path}.`)) return true;
  }
  return false;
}

function hasCrdtDescendant(path: string, crdtFields: ReadonlySet<string>): boolean {
  for (const field of crdtFields) {
    if (field === path || field.startsWith(`${path}.`)) return true;
  }
  return false;
}
