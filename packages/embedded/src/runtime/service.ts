import type { ScheduledFunctionKind } from "../storage/types";
import { Reference } from "../lib/reference";
import { EMBEDDED_LOCAL_REFERENCE, Local } from "../local/internal";
import type { FunctionReference } from "./functions";
import { EmbeddedInvalidArgumentError } from "../lib/error";

export interface RuntimeCalls {
  kind(ref: FunctionReference): Promise<ScheduledFunctionKind>;
  /**
   * Runs a mutation; as scheduled job `job`, its commit completes the job. `partition` fences it
   * to the identity partition it was leased in.
   */
  mutation(
    ref: FunctionReference,
    args?: Record<string, unknown>,
    job?: string,
    partition?: string,
  ): Promise<unknown>;
  /** Runs an action; as scheduled job `job`, its request names the job. */
  action(
    ref: FunctionReference,
    args?: Record<string, unknown>,
    partition?: string,
    job?: string,
  ): Promise<unknown>;
  query(ref: FunctionReference, args?: Record<string, unknown>): Promise<unknown>;
}

export function functionName(ref: FunctionReference): string {
  const local = Local.decode(ref)?.[EMBEDDED_LOCAL_REFERENCE];
  if (local !== undefined) return local;
  if (typeof ref === "string") return ref;
  if ("kind" in ref)
    throw new EmbeddedInvalidArgumentError("Expected a registered local function reference.");
  return Reference.read(ref);
}
