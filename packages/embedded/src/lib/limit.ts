import type { TransactionMetrics } from "convex/server";

import { LIMITS } from "./limits";
import type { Room } from "../../../../docs/spec/runtime/limits/transactions.yaml";

/**
 * A limit Convex sets one transaction, under the name `ctx.meta.getTransactionMetrics` reports it
 * by (convex-js `src/server/meta.ts` `TransactionMetrics`, 1.48.0; convex-backend
 * `isolate/src/environment/udf/async_syscall.rs` `tx_metrics`).
 */
export type Metric = keyof TransactionMetrics;

/** An amount of each metric: spent, left, or held back. */
export type Usage = Readonly<Record<Metric, number>>;

/** convex-backend `crates/database/src/reads.rs` `OVER_LIMIT_HELP`. */
const OVER_LIMIT_HELP =
  "Consider using smaller limits in your queries, paginating your queries, or using indexed queries with a selective index range expressions.";

/** The phrase each limit's refusal opens with, which names the limit it crossed. */
const PHRASES: Readonly<Record<Metric, string>> = {
  documentsRead: "Too many documents read",
  bytesRead: "Too many bytes read",
  databaseQueries: "Too many reads",
  documentsWritten: "Too many writes",
  bytesWritten: "Too many bytes written",
  functionsScheduled: "Too many functions scheduled",
  scheduledFunctionArgsBytes: "Too large total size of the arguments of scheduled functions",
  filesWritten: "Too many files stored",
  fileWriteBytes: "Too large total size of the files stored",
  filesRead: "Too many files read",
  fileReadBytes: "Too large total size of the files read",
};

/** convex-backend `common/src/fmt.rs` `BYTE_UNITS`, largest first. */
const BYTE_UNITS: ReadonlyArray<readonly [number, string]> = [
  [2 ** 30, "GiB"],
  [1_000_000_000, "GB"],
  [2 ** 20, "MiB"],
  [1_000_000, "MB"],
  [2 ** 10, "KiB"],
  [1_000, "KB"],
];

/**
 * Convex's limits on one transaction (`LIMITS`, https://docs.convex.dev/production/state/limits)
 * and the text it refuses a transaction past one with, read from convex-backend at
 * `dfed7320f1a199b6de3781027e0717c87fe625be` (`database/src/reads.rs` `record_read_document`,
 * `record_indexed_directly`, `database/src/writes.rs` `update`, `model/src/scheduled_jobs/mod.rs`
 * `check_scheduling_limits`; at `868554ba04ea5fe1b4c4b88136146865eeee3432`,
 * `isolate/src/environment/udf/async_syscall.rs` `file_storage_store`, `check_file_read_limits`). The device's meter refuses with it and the deployment's recognises
 * it, so both name a limit alike.
 */
export class Limit {
  /** Every metric, in the order Convex checks them. */
  static readonly METRICS: readonly Metric[] = [
    "documentsRead",
    "bytesRead",
    "databaseQueries",
    "documentsWritten",
    "bytesWritten",
    "functionsScheduled",
    "scheduledFunctionArgsBytes",
    "filesWritten",
    "fileWriteBytes",
    "filesRead",
    "fileReadBytes",
  ];

  static readonly OF: Usage = {
    documentsRead: LIMITS.documentsRead,
    bytesRead: LIMITS.bytesRead,
    databaseQueries: LIMITS.indexRanges,
    documentsWritten: LIMITS.documentsWritten,
    bytesWritten: LIMITS.bytesWritten,
    functionsScheduled: LIMITS.functionsScheduled,
    scheduledFunctionArgsBytes: LIMITS.scheduledArgumentBytes,
    filesWritten: LIMITS.filesWritten,
    fileWriteBytes: LIMITS.fileWriteBytes,
    filesRead: LIMITS.filesRead,
    fileReadBytes: LIMITS.fileReadBytes,
  };

  /** Convex's text refusing a transaction past `limit` of `metric`. */
  static text(metric: Metric, limit: number = Limit.OF[metric]): string {
    const phrase = PHRASES[metric];
    switch (metric) {
      case "documentsRead":
      case "databaseQueries":
        return `${phrase} in a single function execution (limit: ${limit}). ${OVER_LIMIT_HELP}`;
      case "bytesRead":
        return `${phrase} in a single function execution (limit: ${limit} bytes). ${OVER_LIMIT_HELP}`;
      case "documentsWritten":
        return `${phrase} in a single function execution (limit: ${limit})`;
      case "bytesWritten":
        return `${phrase} in a single function execution (limit: ${Limit.#bytes(limit)})`;
      case "functionsScheduled":
        return `${phrase} by this mutation (limit: ${limit})`;
      case "scheduledFunctionArgsBytes":
        return `${phrase} from this mutation (limit: ${limit} bytes)`;
      case "filesWritten":
      case "filesRead":
        return `${phrase} by this mutation (limit: ${limit})`;
      case "fileWriteBytes":
      case "fileReadBytes":
        return `${phrase} by this mutation (limit: ${limit} bytes)`;
    }
  }

  /**
   * Convex's text refusing a call of `functionName` whose arguments measure `bytes`
   * (convex-backend `udf/src/helpers.rs`, sizes as `humansize`'s `BINARY` writes them).
   */
  static arguments(functionName: string, bytes: number): string {
    return `Arguments for ${functionName} are too large (actual: ${Limit.#sized(bytes)}, limit: ${Limit.#sized(LIMITS.functionArgumentBytes)})`;
  }

  /**
   * Convex's text refusing a return of `functionName` that measures `bytes` (convex-backend
   * `isolate/src/helpers.rs` `deserialize_udf_result_inner`).
   */
  static result(functionName: string, bytes: number): string {
    return `Function ${functionName} return value is too large (actual: ${Limit.#sized(bytes)}, limit: ${Limit.#sized(LIMITS.functionResultBytes)})`;
  }

  /** {@link Room}: a later record's replay past the room its call has left, which ends the call. */
  static contexts(this: void): string {
    return `A push call opens at most ${LIMITS.pushContexts - LIMITS.settleContexts} nested calls past its first record's`;
  }

  /** A size as `humansize`'s `BINARY` writes it. */
  static #sized(size: number): string {
    const units = ["B", "KiB", "MiB", "GiB", "TiB"];
    let unit = 0;
    let scaled = size;
    while (scaled >= 1024 && unit < units.length - 1) {
      scaled /= 1024;
      unit++;
    }
    return `${unit === 0 ? scaled : Number(scaled.toFixed(2))} ${units[unit] ?? "B"}`;
  }

  /** The metric a refusal's text names, by the phrase it opens with. */
  static named(message: string): Metric | undefined {
    return Limit.METRICS.find((metric) => message.includes(PHRASES[metric]));
  }

  /** convex-backend `common/src/fmt.rs` `format_bytes`. */
  static #bytes(bytes: number): string {
    if (bytes === 0) return "0 bytes";
    for (const [unit, name] of BYTE_UNITS) {
      if (bytes < unit) continue;
      if (bytes % unit === 0) return `${bytes / unit} ${name}`;
      if ((bytes * 10) % unit === 0)
        return `${Math.floor(bytes / unit)}.${Math.floor((bytes * 10) / unit) % 10} ${name}`;
    }
    return `${bytes} bytes`;
  }
}
