import type { StoreBinding } from "../storage/binding";
import type { RuntimeStorageWriter, ScheduledFunctionKind } from "../storage/types";
import { Reference } from "../lib/reference";
import { EMBEDDED_LOCAL_REFERENCE, Local } from "../local/internal";
import type { FunctionReference } from "./functions";
import { EmbeddedInvalidArgumentError } from "../lib/error";

export interface RuntimeCalls {
  kind(ref: FunctionReference): Promise<ScheduledFunctionKind>;
  /** Runs a mutation; as scheduled job `job`, its commit completes the job. */
  mutation(ref: FunctionReference, args?: Record<string, unknown>, job?: string): Promise<unknown>;
  action(ref: FunctionReference, args?: Record<string, unknown>): Promise<unknown>;
  query(ref: FunctionReference, args?: Record<string, unknown>): Promise<unknown>;
}

/**
 * `fullStore` is an unchecked widening, and the runner's store is a `RuntimeStorageWriter`: the
 * bench and runtime fakes that reach `LocalRunner` implement none of these members, so the
 * optionality is load-bearing and every read of one stays guarded.
 */
export type ServiceStore = RuntimeStorageWriter &
  Partial<Pick<StoreBinding, "blob" | "clear" | "file" | "schedule" | "upload">>;

export function fullStore(store: RuntimeStorageWriter): ServiceStore {
  return store as ServiceStore;
}

export function functionName(ref: FunctionReference): string {
  const local = Local.decode(ref)?.[EMBEDDED_LOCAL_REFERENCE];
  if (local !== undefined) return local;
  if (typeof ref === "string") return ref;
  if ("kind" in ref)
    throw new EmbeddedInvalidArgumentError("Expected a registered local function reference.");
  return Reference.read(ref);
}
