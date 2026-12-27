import type { Deployment } from "../../../../docs/spec/mutations/replay.yaml";
import type { Nested } from "../../../../docs/spec/runtime/meta.yaml";

const TO_REFERENCE_PATH: unique symbol = Symbol.for("toReferencePath");
const FUNCTION_NAME: unique symbol = Symbol.for("functionName");
const CHILD_PREFIX = "_reference/childComponent/";
const COMPONENT_PREFIX = `${CHILD_PREFIX}embedded/`;

export function referencePath(reference: unknown): string | undefined {
  if (typeof reference !== "object" || reference === null) return undefined;
  const path: unknown = Reflect.get(reference, TO_REFERENCE_PATH);
  return typeof path === "string" ? path : undefined;
}

export function applicationName(reference: unknown): string | undefined {
  if (typeof reference === "string")
    return reference.startsWith("function://") ? undefined : reference;
  if ((typeof reference !== "object" && typeof reference !== "function") || reference === null)
    return undefined;
  const name: unknown = Reflect.get(reference, FUNCTION_NAME);
  return typeof name === "string" ? name : undefined;
}

export function componentPath(reference: unknown): string | undefined {
  const path = referencePath(reference);
  return path?.startsWith(COMPONENT_PREFIX) ? path : undefined;
}

/** {@link Deployment} */
export function installedPath(reference: unknown): string | undefined {
  const path = referencePath(reference);
  return path?.startsWith(CHILD_PREFIX) && !path.startsWith(COMPONENT_PREFIX)
    ? path.slice(CHILD_PREFIX.length)
    : undefined;
}

/** {@link Nested} */
export function pathReference(path: string): object {
  return { [TO_REFERENCE_PATH]: path };
}
