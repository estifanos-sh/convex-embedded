import type { Decoders } from "../../../../docs/engineering/shape.yaml";
import type { Installed, Located } from "../../../../docs/spec/runtime/shim.yaml";

/** {@link Installed} */
const LISTED = Array.isArray;

/** {@link Decoders} */
export function record(value: unknown): Record<string, unknown> | undefined {
  return value !== null && typeof value === "object" && !LISTED(value)
    ? (value as Record<string, unknown>)
    : undefined;
}

export function text(value: unknown): string | undefined {
  return typeof value === "string" ? value : undefined;
}

export function number(value: unknown): number | undefined {
  return typeof value === "number" ? value : undefined;
}

/** {@link Located} */
export function data(target: object, key: PropertyKey): unknown {
  for (let at: object | null = target; at !== null; at = Reflect.getPrototypeOf(at)) {
    const descriptor = Reflect.getOwnPropertyDescriptor(at, key);
    if (descriptor !== undefined) return "value" in descriptor ? descriptor.value : undefined;
  }
  return undefined;
}
