import { getFunctionName, type FunctionReference, type FunctionType } from "convex/server";

import type { ComponentApi } from "../../src/component/_generated/component";
import { at, forged } from "./value";

const TO_REFERENCE_PATH: unique symbol = Symbol.for("toReferencePath");

/**
 * A stand-in for a Convex function reference: only its path, the way the server reads it. It is
 * typed as the reference it stands in for, so a handler can run it; the one cast is the fake's.
 */
export type Reference<T extends FunctionType = FunctionType> = FunctionReference<
  T,
  "public" | "internal",
  Record<string, unknown>,
  unknown
>;

export const reference = <T extends FunctionType = FunctionType>(path: string): Reference<T> =>
  ({ [TO_REFERENCE_PATH]: path }) as unknown as Reference<T>;

/** References into the embedded component's protocol module. */
export const protocol = <T extends FunctionType = FunctionType>(name: string): Reference<T> =>
  reference(`components/embedded/protocol:${name}`);

/** References the server routes as component calls, by the child-component path form. */
export const child = <T extends FunctionType = FunctionType>(path: string): Reference<T> =>
  reference(`_reference/childComponent/embedded/${path}`);

/** The name a reference carries, real or fake, for tests that route on it. */
export function path(value: unknown): string | undefined {
  const named = at(value, TO_REFERENCE_PATH);
  if (typeof named === "string") return named;
  try {
    return getFunctionName(forged(value));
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
