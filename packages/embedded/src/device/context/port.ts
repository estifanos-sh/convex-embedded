import type { EnginePort } from "../engine";

/**
 * The handler port's operations as the shim asks them, each Convex's syscall of the same name
 * (`convex/server/impl`), its argument the syscall's with Convex values in place of their JSON:
 * the numbers are the port surface the core answers and the `script` contract digests.
 */
export const Op = {
  /** `1.0/get`: `{ id, table?, system }` to a document or `null`. */
  get: 0,
  /** `1.0/queryStream`, synchronous: `{ query }` to a stream's number. */
  stream: 1,
  /** `1.0/queryStreamNext`: `{ stream }` to `{ value, done }`. */
  next: 2,
  /** `1.0/queryCleanup`, synchronous: `{ stream }`. */
  cleanup: 3,
  /** `1.0/queryPage`: `{ query, cursor, endCursor, pageSize, maximumRowsRead, maximumBytesRead }`. */
  page: 4,
  /** `1.0/count`: `{ table }` to a number. */
  count: 5,
  /** `1.0/db/normalizeId`, synchronous: `{ table, id }` to an id or `null`. */
  normalize: 6,
  /** `1.0/getUserIdentity`: the run's identity or `null`. */
  identity: 7,
  /** `1.0/storageGetUrl`: `{ storageId }` to a URL or `null`. */
  fileUrl: 8,
  /** `1.0/storageGetMetadata`: `{ storageId }` to metadata or `null`. */
  fileMetadata: 9,
  /** `environmentVariables/get`, synchronous: `{ name }` to a string or `null`. */
  environment: 10,
  /** `1.0/getFunctionMetadata`: `{ name, componentPath }`. */
  functionMetadata: 11,
  /** `1.0/getTransactionMetrics`. */
  transactionMetrics: 12,
  /** `1.0/getDeploymentMetadata`. */
  deploymentMetadata: 13,
  /** `1.0/getSnapshotTs`, synchronous: a bigint. */
  snapshot: 14,
  /** `1.0/getRequestMetadata`. */
  requestMetadata: 15,
  /** `1.0/insert`: `{ table, value }` to the new id. */
  insert: 16,
  /** `1.0/shallowMerge`: `{ id, table?, value, unset }`, `unset` the top-level fields to remove. */
  patch: 17,
  /** `1.0/replace`: `{ id, table?, value }`. */
  replace: 18,
  /** `1.0/remove`: `{ id, table? }`. */
  delete: 19,
  /** `1.0/schedule`: `{ name, ts, args }` to the job's id. */
  schedule: 20,
  /** `1.0/cancel_job`: `{ id }`. */
  cancel: 21,
  /** `1.0/storageDelete`: `{ storageId }`. */
  fileDelete: 22,
  /** `1.0/storageGenerateUploadUrl`: an upload URL. */
  uploadUrl: 23,
  /** A nested query or mutation's start, synchronous: `{ kind, name, args }` to its arguments. */
  nest: 24,
  /** A nested call's end, synchronous: `{ result }` to the result as its validator admits it. */
  unnest: 25,
  /** A nested mutation that threw, synchronous: its writes are rolled back. */
  rewind: 26,
  /** A line the run logged, synchronous: `{ level, text }`. */
  log: 27,
} as const;

/** The effects an action awaits, each answered by the core with [`Engine::complete`]. */
export const Effect = {
  /**
   * `fetch`: `{ url, method, headers, body }` (`headers` the request's name and value pairs,
   * `body` its bytes or `null`) to `{ status, statusText, headers, body, url }` (`headers` pairs
   * in the order the response holds them, `body` its whole bytes). Redirects are not followed:
   * `fetch` follows them itself, as Convex's runtime does.
   */
  fetch: 0,
  /** A timer: `{ until }`, the wall-clock time it wakes at, on the scheduled-job clock. */
  sleep: 1,
  /** `1.0/actions/query`, `mutation`, `action`: `{ kind, name, args }` to the result. */
  call: 2,
  /** `1.0/actions/schedule`: `{ name, ts, args }` to the job's id. */
  schedule: 3,
  /** `1.0/actions/cancel_job`: `{ id }`. */
  cancel: 4,
  /** `1.0/storageStore`: `{ bytes, contentType, sha256 }` to the storage id. */
  fileStore: 5,
  /** `1.0/storageGet`: `{ storageId }` to `{ bytes, contentType }` or `null`. */
  fileGet: 6,
} as const;

/** The port as the shim's receivers call it. */
export class Port {
  constructor(private readonly engine: EnginePort) {}

  read(op: number, argument: unknown): Promise<unknown> {
    return this.engine.read(op, argument);
  }

  write(op: number, argument: unknown): Promise<unknown> {
    return this.engine.write(op, argument);
  }

  sync(op: number, argument: unknown): unknown {
    return this.engine.sync(op, argument);
  }

  effect(op: number, argument: unknown): Promise<unknown> {
    return this.engine.effect(op, argument);
  }
}
