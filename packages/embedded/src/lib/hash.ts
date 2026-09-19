import { record } from "./record";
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
  const fields = record(value);
  if (fields === undefined) return hashValue(value);
  const { _id: _localOrHostedId, _creationTime: _localOrHostedCreationTime, ...rest } = fields;
  const omitted = [...omittedFields];
  if (omitted.length === 0) return hashValue(rest);
  return hashValue(omitFields(rest, omitted));
}

export function omitFields<T extends Record<string, unknown>>(
  document: T,
  omitted: readonly string[],
): T {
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
  const child = record(value[head]);
  if (child !== undefined) deletePath(child, tail);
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
  // Callers hand over arguments and rows already validated as Convex values; convexToJson throws
  // on anything else, so the claim is checked at runtime.
  return JSON.stringify(sortJson(convexToJson(value as never)));
}

export function sortJson(value: unknown): unknown {
  if (Array.isArray(value)) return value.map(sortJson);
  const fields = record(value);
  if (fields === undefined) return value;
  return Object.fromEntries(
    Object.entries(fields)
      .sort(([left], [right]) => (left < right ? -1 : left > right ? 1 : 0))
      .map(([key, child]) => [key, sortJson(child)]),
  );
}
