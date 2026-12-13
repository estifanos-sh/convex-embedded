import type { TransactionMetrics } from "convex/server";

import { LIMITS } from "./limits";
import type { Convex, Room, Text } from "../../../../docs/spec/runtime/limits/transactions.yaml";

/** {@link Text} */
export type Metric = keyof TransactionMetrics;

/** {@link Text} */
export type Usage = Readonly<Record<Metric, number>>;

/** {@link Text} */
const OVER_LIMIT_HELP =
  "Consider using smaller limits in your queries, paginating your queries, or using indexed queries with a selective index range expressions.";

/** {@link Text} */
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

/** {@link Text} */
const BYTE_UNITS: ReadonlyArray<readonly [number, string]> = [
  [2 ** 30, "GiB"],
  [1_000_000_000, "GB"],
  [2 ** 20, "MiB"],
  [1_000_000, "MB"],
  [2 ** 10, "KiB"],
  [1_000, "KB"],
];

/** {@link Convex} {@link Text} */
export class Limit {
  /** {@link Text} */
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

  constructor(
    readonly metric: Metric,
    readonly limit: number = Limit.OF[metric],
  ) {}

  /** {@link Text} */
  get text(): string {
    const phrase = PHRASES[this.metric];
    switch (this.metric) {
      case "documentsRead":
      case "databaseQueries":
        return `${phrase} in a single function execution (limit: ${this.limit}). ${OVER_LIMIT_HELP}`;
      case "bytesRead":
        return `${phrase} in a single function execution (limit: ${this.limit} bytes). ${OVER_LIMIT_HELP}`;
      case "documentsWritten":
        return `${phrase} in a single function execution (limit: ${this.limit})`;
      case "bytesWritten":
        return `${phrase} in a single function execution (limit: ${Limit.#bytes(this.limit)})`;
      case "functionsScheduled":
        return `${phrase} by this mutation (limit: ${this.limit})`;
      case "scheduledFunctionArgsBytes":
        return `${phrase} from this mutation (limit: ${this.limit} bytes)`;
      case "filesWritten":
      case "filesRead":
        return `${phrase} by this mutation (limit: ${this.limit})`;
      case "fileWriteBytes":
      case "fileReadBytes":
        return `${phrase} by this mutation (limit: ${this.limit} bytes)`;
    }
  }

  /** {@link Text} */
  static text(metric: Metric, limit: number = Limit.OF[metric]): string {
    return new Limit(metric, limit).text;
  }

  /** {@link Text} */
  static arguments(functionName: string, bytes: number): string {
    return `Arguments for ${functionName} are too large (actual: ${Limit.#sized(bytes)}, limit: ${Limit.#sized(LIMITS.functionArgumentBytes)})`;
  }

  /** {@link Text} */
  static result(functionName: string, bytes: number): string {
    return `Function ${functionName} return value is too large (actual: ${Limit.#sized(bytes)}, limit: ${Limit.#sized(LIMITS.functionResultBytes)})`;
  }

  /** {@link Room} */
  static contexts(this: void): string {
    return `A push call opens at most ${LIMITS.pushContexts - LIMITS.settleContexts} nested calls past its first record's`;
  }

  /** {@link Text} */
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

  /** {@link Text} */
  static named(message: string): Metric | undefined {
    return Limit.METRICS.find((metric) => message.includes(PHRASES[metric]));
  }

  /** {@link Text} */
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
