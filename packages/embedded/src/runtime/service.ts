import { getFunctionName } from "convex/server";
import type { RuntimeStorageWriter, ScheduledFunctionKind, StorageBackend } from "../storage/types";
import { localReferenceName } from "../local/internal";
import type { FunctionReference } from "./functions";

export interface RuntimeCalls {
  kind(ref: FunctionReference): Promise<ScheduledFunctionKind>;
  action?(ref: FunctionReference, args?: Record<string, unknown>): Promise<unknown>;
  mutation(ref: FunctionReference, args?: Record<string, unknown>): Promise<unknown>;
  query(ref: FunctionReference, args?: Record<string, unknown>): Promise<unknown>;
}

/**
 * `fullStore` is an unchecked widening, and the runner's store is a `RuntimeStorageWriter`: the
 * bench and runtime fakes that reach `createRunner` implement none of these members, so the
 * optionality is load-bearing and every read of one stays guarded.
 */
export type ServiceStore = RuntimeStorageWriter &
  Partial<
    Pick<
      StorageBackend,
      | "blob"
      | "clear"
      | "dirtyHeadsDebugRead"
      | "file"
      | "ledger"
      | "remoteDocDebugRead"
      | "schedule"
      | "upload"
    >
  >;

export function fullStore(store: RuntimeStorageWriter): ServiceStore {
  return store as ServiceStore;
}

export function functionName(ref: FunctionReference): string {
  const local = localReferenceName(ref);
  if (local !== undefined) return local;
  if (typeof ref === "string") return ref;
  if ("kind" in ref) throw new Error("Expected a registered local function reference.");
  return getFunctionName(ref);
}
