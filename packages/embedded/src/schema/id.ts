/**
 * The one walk behind all three id translation seams (`law:id-seams`): given a validator and a
 * value it names every position the validator declares to be a document id, so a read can publish
 * the local twin, an admission can substitute it, and a replay can compare it.
 *
 * @remarks
 * The dispatch is closed over the validator kinds `convex/values` can produce, in both spellings: a
 * `Validator` instance spells `kind` and its exported JSON spells `type`, and the two disagree on
 * three names (`float64`/`number`, `int64`/`bigint`, and the JSON side's `ObjectFieldType` wrapper).
 * A kind this module does not classify raises rather than contributing nothing, because a silent
 * empty result is invisible at every seam at once and reads a hosted id straight through to the
 * application — the widening `law:id-no-widening` forbids. Every seam survives the raise as a
 * visible fault: the read falls back to the local compute and the tick reports `EMBEDDED_DESYNC`,
 * the argument seam refuses admission before the handler runs, and the result seam fails the
 * mutation rather than letting an untranslated id cross.
 *
 * `v.any()` is terminal, and that is a limit of validator-driven translation rather than a
 * guarantee: a value under `v.any()` may hold ids no validator describes and no walk can find them.
 *
 * @internal
 */

/** Kinds whose value can hold an id position; the walk descends into each. @internal */
const CARRIES_IDS = ["array", "id", "object", "record", "union"] as const;

/** Kinds that hold no id position, in both the instance and the exported-JSON spelling. @internal */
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

/**
 * The closed enumeration the walk dispatches on. Published so a test can hold that it is total
 * against `convex/values` rather than trusting the switch to have kept up.
 *
 * @internal
 */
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
    // A `PropertyValidators` args record spells its fields as its own keys and wraps them in no
    // validator of its own.
    if (isObject(value)) {
      for (const [field, child] of Object.entries(validator)) {
        collect(child, value[field], `${path}/${pointerPart(field)}`, references);
      }
    }
    return;
  }
  switch (kind) {
    case "id": {
      // Convex spells `tableName` on every `v.id`, in both forms. Without one there is no table to
      // look a twin up in, and the reference minted here would name a table that cannot exist.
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
      // A record's keys are dynamic, so the walk takes them from the value the way `array` takes
      // its indices. A key that is itself an id has no pointer to translate at — it is the pointer
      // segment — and every seam reads and splices values at pointers, so the declaration is
      // refused rather than walked past.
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

/** Whether a record's key declaration reaches a `v.id`; keys admit only strings, ids and unions. */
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
