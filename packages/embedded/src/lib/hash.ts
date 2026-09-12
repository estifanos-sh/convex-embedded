import { convexToJson } from "convex/values";

import { sha256Bytes } from "./sha";

const SYNCHRONOUS_DIGEST_MAX_BYTES = 2048;

export async function hashValue(value: unknown): Promise<string> {
  const bytes = new TextEncoder().encode(canonicalJson(value));
  if (bytes.length <= SYNCHRONOUS_DIGEST_MAX_BYTES) return sha256Bytes(bytes);
  return await bytesHash(bytes);
}

export async function bytesHash(bytes: BufferSource): Promise<string> {
  const digest = await crypto.subtle.digest("SHA-256", bytes);
  return Array.from(new Uint8Array(digest), (byte) => byte.toString(16).padStart(2, "0")).join("");
}

export async function hashDocument(
  value: unknown,
  omittedFields: Iterable<string> = [],
): Promise<string> {
  if (value === null || typeof value !== "object" || Array.isArray(value)) return hashValue(value);
  const {
    _id: _localOrHostedId,
    _creationTime: _localOrHostedCreationTime,
    ...rest
  } = value as Record<string, unknown>;
  const omitted = [...omittedFields];
  if (omitted.length === 0) return hashValue(rest);
  return hashValue(omitFields(rest, omitted));
}

export function omitFields(
  document: Record<string, unknown>,
  omitted: readonly string[],
): Record<string, unknown> {
  const result = structuredClone(document);
  for (const field of omitted) deletePath(result, field.split("."));
  return result;
}

function deletePath(value: Record<string, unknown>, path: string[]): void {
  const [head, ...tail] = path;
  if (head === undefined) return;
  if (tail.length === 0) {
    delete value[head];
    return;
  }
  const child = value[head];
  if (child !== null && typeof child === "object" && !Array.isArray(child)) {
    deletePath(child as Record<string, unknown>, tail);
  }
}

export interface ResultKey {
  functionPath: string;
  argsKey: string;
  identity: string;
  schemaHash: string;
  moduleGraphHash: string;
}

export async function resultCacheKey(key: ResultKey): Promise<string> {
  return hashValue({
    functionPath: key.functionPath,
    argsKey: key.argsKey,
    identity: key.identity,
    schemaHash: key.schemaHash,
    moduleGraphHash: key.moduleGraphHash,
  });
}

export function canonicalJson(value: unknown): string {
  return JSON.stringify(sortJson(convexToJson(value as never)));
}

export function sortJson(value: unknown): unknown {
  if (Array.isArray(value)) return value.map(sortJson);
  if (value === null || typeof value !== "object") return value;
  return Object.fromEntries(
    Object.entries(value as Record<string, unknown>)
      .sort(([left], [right]) => (left < right ? -1 : left > right ? 1 : 0))
      .map(([key, child]) => [key, sortJson(child)]),
  );
}
