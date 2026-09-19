import { getFunctionName, type FunctionReference } from "convex/server";

import type { ComponentApi } from "../../src/component/_generated/component";

const TO_REFERENCE_PATH: unique symbol = Symbol.for("toReferencePath");

/** A stand-in for a Convex function reference: only its path, the way the server reads it. */
export type Reference = { readonly [TO_REFERENCE_PATH]: string };

export const reference = (path: string): Reference => ({ [TO_REFERENCE_PATH]: path });

/** References into the embedded component's protocol module. */
export const protocol = (name: string): Reference =>
  reference(`components/embedded/protocol:${name}`);

/** References the server routes as component calls, by the child-component path form. */
export const child = (path: string): Reference =>
  reference(`_reference/childComponent/embedded/${path}`);

/** The name a reference carries, real or fake, for tests that route on it. */
export function path(value: unknown): string | undefined {
  if (typeof value === "object" && value !== null && TO_REFERENCE_PATH in value) {
    return String(value[TO_REFERENCE_PATH]);
  }
  try {
    return getFunctionName(value as FunctionReference<"query" | "mutation" | "action">);
  } catch {
    return undefined;
  }
}

/**
 * A component API whose entries are whatever a test supplies; the server only ever reads the
 * reference paths, so the one cast here is the fake's boundary.
 */
export const component = (api: Record<string, Record<string, unknown>>): ComponentApi<"embedded"> =>
  api as unknown as ComponentApi<"embedded">;
