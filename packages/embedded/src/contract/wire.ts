import { ConvexError } from "convex/values";

import {
  CURRENT_WIRE_CONTRACT_ID,
  WIRE_ERROR_PROTOCOL_MISMATCH,
  type WireContractId,
} from "./generated";

export { CURRENT_WIRE_CONTRACT_ID, type WireContractId } from "./generated";

/** The wire contract this build speaks; any other offered contract is a protocol mismatch. */
export function wireContractId(value: string): WireContractId {
  if (value === CURRENT_WIRE_CONTRACT_ID) return CURRENT_WIRE_CONTRACT_ID;
  throw new ConvexError({
    code: EMBEDDED_PROTOCOL_MISMATCH,
    expected: [CURRENT_WIRE_CONTRACT_ID],
    message: `Embedded wire contract ${value} is not supported.`,
    received: value,
  });
}

/** A replica's runtime stamp with its contract id proven current. */
export function currentRuntime<T extends { contractId: string }>(
  runtime: T,
): T & { contractId: WireContractId } {
  return { ...runtime, contractId: wireContractId(runtime.contractId) };
}

/** Selects an explicitly offered, exact contract. */
export function selectWireContractId(
  offered: readonly string[] | undefined,
): WireContractId | undefined {
  return offered?.includes(CURRENT_WIRE_CONTRACT_ID) ? CURRENT_WIRE_CONTRACT_ID : undefined;
}

export const EMBEDDED_PROTOCOL_MISMATCH = WIRE_ERROR_PROTOCOL_MISMATCH;

/** A call on a component state of another contract, or being reset to this one. */
export function stateRefused(): ConvexError<{
  code: string;
  expected: string[];
  message: string;
}> {
  return new ConvexError({
    code: EMBEDDED_PROTOCOL_MISMATCH,
    expected: [CURRENT_WIRE_CONTRACT_ID],
    message: `The deployment's embedded state is written under another wire contract than ${CURRENT_WIRE_CONTRACT_ID}, or being reset to it.`,
  });
}
export const EMBEDDED_UNAUTHENTICATED_IDENTITY_KEY = "unauthenticated";
