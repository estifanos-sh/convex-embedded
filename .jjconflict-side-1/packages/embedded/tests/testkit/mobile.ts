import { record } from "../../src/lib/record";
import { CURRENT_MOBILE_BRIDGE_CONTRACT_ID } from "../../src/expo/contract";

export interface NativeEnvelope {
  bridgeContractId: string;
  buffers: Uint8Array[];
  json: string;
  operation: string;
}

/** The request envelope as the native side reads it: exactly the bridge contract's shape. */
export function decodeRequest(bytes: Uint8Array): NativeEnvelope {
  const request = record(JSON.parse(new TextDecoder().decode(bytes)));
  const keys = Object.keys(request ?? {});
  const { bridgeContractId, buffers, json, operation } = request ?? {};
  if (
    request === undefined ||
    keys.length !== 4 ||
    bridgeContractId !== CURRENT_MOBILE_BRIDGE_CONTRACT_ID ||
    typeof operation !== "string" ||
    typeof json !== "string" ||
    !Array.isArray(buffers) ||
    !buffers.every((buffer): buffer is string => typeof buffer === "string")
  ) {
    throw new Error("Convex Embedded native binding received an invalid request envelope.");
  }
  return {
    bridgeContractId,
    buffers: buffers.map((buffer) => Uint8Array.from(Buffer.from(buffer, "base64"))),
    json,
    operation,
  };
}
