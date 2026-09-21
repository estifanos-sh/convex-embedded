import { getFunctionName } from "convex/server";
import type { StorageBackend } from "../storage/binding";
import type { RuntimeStorageWriter, ScheduledFunctionKind } from "../storage/types";
import { EMBEDDED_LOCAL_REFERENCE, Local } from "../local/internal";
import type { FunctionReference } from "./functions";

export interface RuntimeCalls {
  kind(ref: FunctionReference): Promise<ScheduledFunctionKind>;
  action?(ref: FunctionReference, args?: Record<string, unknown>): Promise<unknown>;
  mutation(ref: FunctionReference, args?: Record<string, unknown>): Promise<unknown>;
  query(ref: FunctionReference, args?: Record<string, unknown>): Promise<unknown>;
}

/**
 * `fullStore` is an unchecked widening, and the runner's store is a `RuntimeStorageWriter`: the
 * bench and runtime fakes that reach `LocalRunner` implement none of these members, so the
 * optionality is load-bearing and every read of one stays guarded.
 */
export type ServiceStore = RuntimeStorageWriter &
  Partial<
    Pick<StorageBackend, "blob" | "clear" | "debug" | "file" | "ledger" | "schedule" | "upload">
  >;

export function fullStore(store: RuntimeStorageWriter): ServiceStore {
  return store as ServiceStore;
}

export function functionName(ref: FunctionReference): string {
  const local = Local.decode(ref)?.[EMBEDDED_LOCAL_REFERENCE];
  if (local !== undefined) return local;
  if (typeof ref === "string") return ref;
  if ("kind" in ref) throw new Error("Expected a registered local function reference.");
  return getFunctionName(ref);
}
