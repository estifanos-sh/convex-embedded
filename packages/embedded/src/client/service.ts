import { Reference } from "../lib/reference";
import { EMBEDDED_LOCAL_REFERENCE, Registration } from "../local/registration";
import type { FunctionReference } from "./functions";
import { EmbeddedInvalidArgumentError } from "../lib/error";

export function functionName(ref: FunctionReference): string {
  const local = Registration.decode(ref)?.[EMBEDDED_LOCAL_REFERENCE];
  if (local !== undefined) return local;
  if (typeof ref === "string") return ref;
  if ("kind" in ref)
    throw new EmbeddedInvalidArgumentError("Expected a registered local function reference.");
  return Reference.decode(ref);
}
