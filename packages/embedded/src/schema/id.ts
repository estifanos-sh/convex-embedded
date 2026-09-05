const CARRIES_IDS = ["array", "id", "object", "record", "union"] as const;

const TERMINAL = [
  "any",
  "bigint",
  "boolean",
  "bytes",
  "commitTs",
  "float64",
  "int64",
  "literal",
  "null",
  "number",
  "string",
] as const;

export const validatorIdKinds: {
  readonly carriesIds: readonly string[];
  readonly terminal: readonly string[];
} = { carriesIds: CARRIES_IDS, terminal: TERMINAL };

const terminalKinds = new Set<string>(TERMINAL);

export type ValidatorIdReference = { path: string; table: string };
export type ValidatorIdValue = ValidatorIdReference & { id: string };

export function validatorIdReferences(validator: unknown, value: unknown): ValidatorIdReference[] {
  const references = new Map<string, ValidatorIdReference>();
  collect(validator, value, "", references);
  return [...references.values()].sort((left, right) => left.path.localeCompare(right.path));
}

export function validatorIdValues(validator: unknown, value: unknown): ValidatorIdValue[] {
  return validatorIdReferences(validator, value).flatMap((reference) => {
    const id = pointerRead(value, reference.path);
    return id === undefined ? [] : [{ ...reference, id }];
  });
}

interface ValidatorShape {
  kind?: string;
  type?: string;
  fields?: Record<string, unknown>;
  element?: unknown;
  members?: unknown[];
  key?: unknown;
  keys?: unknown;
  values?: unknown;
  value?: unknown;
  tableName?: string;
}

function collect(
  validator: unknown,
  value: unknown,
  path: string,
  references: Map<string, ValidatorIdReference>,
): void {
  if (validator === null || validator === undefined) return;
  const shape = validator as ValidatorShape;
  const kind = shape.kind ?? shape.type;
  if (kind === undefined) {
    if (!isObject(validator)) throw fault("a validator naming no kind", path);
    if (isObject(value)) {
      for (const [field, child] of Object.entries(validator)) {
        collect(child, value[field], `${path}/${pointerPart(field)}`, references);
      }
    }
    return;
  }
  switch (kind) {
    case "id": {
      const table = shape.tableName;
      if (typeof table !== "string" || table === "") {
        throw fault("a v.id validator naming no table", path);
      }
      if (typeof value === "string") references.set(path, { path, table });
      return;
    }
    case "object": {
      if (!isObject(value)) return;
      for (const [field, child] of Object.entries(shape.fields ?? jsonFields(shape.value))) {
        collect(child, value[field], `${path}/${pointerPart(field)}`, references);
      }
      return;
    }
    case "array": {
      if (!Array.isArray(value)) return;
      const element = shape.element ?? shape.value;
      value.forEach((child, index) => collect(element, child, `${path}/${index}`, references));
      return;
    }
    case "record": {
      if (declaresId(shape.key ?? shape.keys, path)) {
        throw fault("a v.record whose keys are v.id, which no seam can translate", path);
      }
      if (!isObject(value)) return;
      const element = fieldType(shape.value ?? shape.values);
      for (const [key, child] of Object.entries(value)) {
        collect(element, child, `${path}/${pointerPart(key)}`, references);
      }
      return;
    }
    case "union": {
      const members = shape.members ?? (Array.isArray(shape.value) ? shape.value : []);
      for (const member of members) collect(member, value, path, references);
      return;
    }
    default: {
      if (terminalKinds.has(kind)) return;
      throw fault(`an unclassified validator kind ${JSON.stringify(kind)}`, path);
    }
  }
}

function declaresId(validator: unknown, path: string): boolean {
  if (validator === null || validator === undefined) return false;
  const shape = validator as ValidatorShape;
  const kind = shape.kind ?? shape.type;
  if (kind === "id") return true;
  if (kind === "union") {
    const members = shape.members ?? (Array.isArray(shape.value) ? shape.value : []);
    return members.some((member) => declaresId(member, path));
  }
  if (kind !== undefined && terminalKinds.has(kind)) return false;
  throw fault(`a v.record key validator of kind ${JSON.stringify(kind)}`, path);
}

function fault(what: string, path: string): Error {
  return new Error(`id seam: ${what} at ${path === "" ? "/" : path}`);
}

function fieldType(descriptor: unknown): unknown {
  return isObject(descriptor) && "fieldType" in descriptor ? descriptor.fieldType : descriptor;
}

function jsonFields(value: unknown): Record<string, unknown> {
  if (!isObject(value)) return {};
  return Object.fromEntries(
    Object.entries(value).map(([field, descriptor]) => [field, fieldType(descriptor)]),
  );
}

function isObject(value: unknown): value is Record<string, unknown> {
  return value !== null && typeof value === "object" && !Array.isArray(value);
}

export function pointerPart(value: string): string {
  return value.replaceAll("~", "~0").replaceAll("/", "~1");
}

function pointerRead(value: unknown, path: string): string | undefined {
  if (path === "") return typeof value === "string" ? value : undefined;
  let current = value;
  for (const raw of path.slice(1).split("/")) {
    if (current === null || typeof current !== "object") return undefined;
    const part = raw.replaceAll("~1", "/").replaceAll("~0", "~");
    current = (current as Record<string, unknown>)[part];
  }
  return typeof current === "string" ? current : undefined;
}
