import type { Unstamped, Offered } from "../../../../docs/spec/sync/contracts.yaml";
import { ConvexError } from "convex/values";

import {
  CURRENT_WIRE_CONTRACT_ID,
  WIRE_ERROR_PROTOCOL_MISMATCH,
  type WireContractId,
} from "./generated";

export {
  CURRENT_LINK_CONTRACT_ID,
  CURRENT_WIRE_CONTRACT_ID,
  RELEASE,
  type WireContractId,
} from "./generated";

/** {@link Offered} */
export function wireContractId(value: string): WireContractId {
  if (value === CURRENT_WIRE_CONTRACT_ID) return CURRENT_WIRE_CONTRACT_ID;
  throw new ConvexError({
    code: EMBEDDED_PROTOCOL_MISMATCH,
    expected: [CURRENT_WIRE_CONTRACT_ID],
    message: `Embedded wire contract ${value} is not supported.`,
    received: value,
  });
}

/** {@link Offered} */
export function selectWireContractId(
  offered: readonly string[] | undefined,
): WireContractId | undefined {
  return offered?.includes(CURRENT_WIRE_CONTRACT_ID) ? CURRENT_WIRE_CONTRACT_ID : undefined;
}

export const EMBEDDED_PROTOCOL_MISMATCH = WIRE_ERROR_PROTOCOL_MISMATCH;

/** {@link Unstamped} */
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
