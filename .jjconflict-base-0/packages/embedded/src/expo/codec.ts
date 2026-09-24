import { record } from "../lib/record";
import { CURRENT_MOBILE_BRIDGE_CONTRACT_ID } from "./contract";
const BUFFER = "$buffer";
const FLOAT = "$float";
const INTEGER = "$integer";
const FLOAT_VIEW = new DataView(new ArrayBuffer(8));

/*
 * The bridge carries one JSON envelope each way. Its payload is JSON text whose bytes travel as
 * `$buffer` indexes into the envelope's base64 buffers, and whose values beyond JSON's own travel
 * as `$integer` digits and `$float` bits.
 */

interface NativeEnvelope {
  bridgeContractId: string;
  operation: string;
  json: string;
  buffers: string[];
}

interface NativeError {
  code: string;
  message: string;
}

interface NativeResponse {
  ok: boolean;
  json: string;
  buffers: Uint8Array[];
  error: NativeError | null;
  bridgeContractId: string;
}

export function encodeRequest(operation: string, value?: unknown): Uint8Array {
  const buffers: Uint8Array[] = [];
  const json = JSON.stringify(split(value, buffers)) ?? "null";
  const envelope: NativeEnvelope = {
    bridgeContractId: CURRENT_MOBILE_BRIDGE_CONTRACT_ID,
    operation,
    json,
    buffers: buffers.map(base64),
  };
  return new TextEncoder().encode(JSON.stringify(envelope));
}

function hasKeys(value: object, expected: string[]): boolean {
  const keys = Object.keys(value);
  return keys.length === expected.length && expected.every((key) => keys.includes(key));
}

/** The native envelope, when the binding answered with exactly the shape the bridge contract names. */
function envelope(value: unknown): NativeResponse | undefined {
  const response = record(value);
  if (response === undefined) return undefined;
  if (!hasKeys(response, ["ok", "json", "buffers", "error", "bridgeContractId"])) return undefined;
  const { ok, json, buffers, error, bridgeContractId } = response;
  if (bridgeContractId !== CURRENT_MOBILE_BRIDGE_CONTRACT_ID) return undefined;
  if (typeof ok !== "boolean" || typeof json !== "string" || !Array.isArray(buffers)) {
    return undefined;
  }
  const bytes = buffers.flatMap((buffer) => (typeof buffer === "string" ? [decode(buffer)] : []));
  if (bytes.length !== buffers.length) return undefined;
  if (error === null) return { ok, json, buffers: bytes, error: null, bridgeContractId };
  const failure = record(error);
  const code = failure?.code;
  const message = failure?.message;
  if (failure === undefined || !hasKeys(failure, ["code", "message"])) return undefined;
  if (typeof code !== "string" || typeof message !== "string") return undefined;
  return { ok, json, buffers: bytes, error: { code, message }, bridgeContractId };
}

/**
 * The answer to one operation, as the type its path declares: the bridge contract pins the
 * native side to the same table, so what it wrote is read back as what it wrote.
 */
export function decodeResponse<T>(bytes: Uint8Array): T {
  let parsed: unknown;
  try {
    parsed = JSON.parse(new TextDecoder().decode(bytes));
  } catch {
    parsed = undefined;
  }
  const response = envelope(parsed);
  if (response === undefined) {
    throw new Error("Convex Embedded native binding returned an invalid response envelope.");
  }
  if (!response.ok) {
    const code = response.error?.code ?? "native";
    const message = response.error?.message ?? "Native operation failed.";
    throw new Error(`[convex-embedded:${code}] ${message}`);
  }
  return JSON.parse(response.json, (_key, value: unknown) => join(value, response.buffers));
}

function split(value: unknown, buffers: Uint8Array[]): unknown {
  if (value instanceof Uint8Array) {
    const index = buffers.length;
    buffers.push(value);
    return { [BUFFER]: index };
  }
  if (typeof value === "bigint") return { [INTEGER]: value.toString() };
  if (typeof value === "number" && (!Number.isFinite(value) || Object.is(value, -0))) {
    FLOAT_VIEW.setFloat64(0, value, false);
    return { [FLOAT]: FLOAT_VIEW.getBigUint64(0, false).toString(16).padStart(16, "0") };
  }
  if (Array.isArray(value)) return value.map((child) => split(child, buffers));
  if (value && typeof value === "object") {
    return Object.fromEntries(
      Object.entries(value)
        .filter(([, child]) => child !== undefined)
        .map(([key, child]) => [key, split(child, buffers)]),
    );
  }
  return value;
}

/** A marker object as the value it stands for; any other value as itself. */
function join(value: unknown, buffers: Uint8Array[]): unknown {
  const fields = record(value);
  if (fields === undefined || Object.keys(fields).length !== 1) return value;
  if (typeof fields[BUFFER] === "number") {
    const bytes = buffers[fields[BUFFER]];
    if (!bytes) throw new Error("Convex Embedded native response referenced a missing buffer.");
    return bytes;
  }
  if (typeof fields[INTEGER] === "string") return BigInt(fields[INTEGER]);
  if (typeof fields[FLOAT] === "string") {
    const bits = fields[FLOAT];
    if (!/^[0-9a-f]{16}$/i.test(bits)) {
      throw new Error("Convex Embedded native response returned an invalid float marker.");
    }
    FLOAT_VIEW.setBigUint64(0, BigInt(`0x${bits}`), false);
    return FLOAT_VIEW.getFloat64(0, false);
  }
  return value;
}

function base64(bytes: Uint8Array): string {
  let binary = "";
  for (const byte of bytes) binary += String.fromCharCode(byte);
  return btoa(binary);
}

function decode(text: string): Uint8Array {
  return Uint8Array.from(atob(text), (character) => character.charCodeAt(0));
}
