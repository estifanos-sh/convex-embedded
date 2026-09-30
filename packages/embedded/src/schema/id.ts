import { EmbeddedDefinitionError } from "../lib/error";
import { record } from "../lib/record";
import { Pointer } from "../lib/pointer";

const CARRIES_IDS = ["array", "id", "object", "record", "union"] as const;
const TERMINAL = [
  "any",
  "bigint",
  "boolean",
  "bytes",
  "commitTs",
  "literal",
  "null",
  "number",
  "string",
] as const;

/** The closed enumeration of exported validator kinds the walk dispatches on. */
export const validatorIdKinds: {
  readonly carriesIds: readonly string[];
  readonly terminal: readonly string[];
} = { carriesIds: CARRIES_IDS, terminal: TERMINAL };

const terminalKinds = new Set<string>(validatorIdKinds.terminal);

export type ValidatorIdReference = { path: string; table: string };
export type ValidatorIdValue = ValidatorIdReference & { id: string };

/** Every position in `value` that `validator`, in Convex's exported JSON form, declares a `v.id`. */
export function validatorIdReferences(validator: unknown, value: unknown): ValidatorIdReference[] {
  const references = new Map<string, ValidatorIdReference>();
  collect(validator, value, "", references);
  return [...references.values()].sort((left, right) => left.path.localeCompare(right.path));
}

export function validatorIdValues(validator: unknown, value: unknown): ValidatorIdValue[] {
  return validatorIdReferences(validator, value).flatMap((reference) => {
    const id = Pointer.read(value, reference.path);
    return typeof id === "string" ? [{ ...reference, id }] : [];
  });
}

function collect(
  validator: unknown,
  value: unknown,
  path: string,
  references: Map<string, ValidatorIdReference>,
): void {
  const shape = record(validator);
  if (shape === undefined) return;
  const kind = shape.type;
  if (typeof kind !== "string") throw fault("a validator naming no kind", path);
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
      const object = record(value);
      if (object === undefined) return;
      const fields = record(shape.value) ?? {};
      for (const [field, child] of Object.entries(fields)) {
        collect(
          record(child)?.fieldType,
          object[field],
          `${path}/${pointerPart(field)}`,
          references,
        );
      }
      // A tree renders each node with the `children` its validator never declares (a validated
      // object cannot hold an undeclared key), each child a node of the same validator.
      const children = object.children;
      if (!Object.hasOwn(fields, "children") && Array.isArray(children)) {
        children.forEach((child, index) =>
          collect(validator, child, `${path}/children/${index}`, references),
        );
      }
      return;
    }
    case "array": {
      if (!Array.isArray(value)) return;
      value.forEach((child, index) => collect(shape.value, child, `${path}/${index}`, references));
      return;
    }
    case "record": {
      if (declaresId(shape.keys, path)) {
        throw fault("a v.record whose keys are v.id, which no seam can translate", path);
      }
      const element = record(shape.values)?.fieldType;
      for (const [key, child] of Object.entries(record(value) ?? {})) {
        collect(element, child, `${path}/${pointerPart(key)}`, references);
      }
      return;
    }
    case "union": {
      for (const member of Array.isArray(shape.value) ? shape.value : []) {
        collect(member, value, path, references);
      }
      return;
    }
    default: {
      if (terminalKinds.has(kind)) return;
      throw fault(`an unclassified validator kind ${JSON.stringify(kind)}`, path);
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
  if (typeof kind === "string" && terminalKinds.has(kind)) return false;
  throw fault(`a v.record key validator of kind ${JSON.stringify(kind)}`, path);
}

function fault(what: string, path: string): EmbeddedDefinitionError {
  return new EmbeddedDefinitionError(`id seam: ${what} at ${path === "" ? "/" : path}`);
}

export function pointerPart(value: string): string {
  return value.replaceAll("~", "~0").replaceAll("/", "~1");
}
