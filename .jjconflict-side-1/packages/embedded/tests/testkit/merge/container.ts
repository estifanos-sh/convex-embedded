import type { ContainerRef, FieldValue } from "../../../src/merge/binding";
import type { ContainerKind } from "../../../src/merge/operation";
import { at } from "../value";

/** The container reference a field value is, of the kind the test expects; anything else fails. */
export function ref<S, K extends ContainerKind>(
  value: FieldValue<S> | null | undefined,
  kind: K,
): ContainerRef<S, K> {
  const bytes = at(value, "id", "bytes");
  const key = at(value, "id", "key");
  if (at(value, "kind") !== kind || !(bytes instanceof ArrayBuffer) || typeof key !== "string") {
    throw new Error(`expected a ${kind} container reference`);
  }
  return { id: { bytes, key }, kind };
}
