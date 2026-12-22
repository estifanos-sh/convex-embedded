import type { Clocked } from "../../../../docs/spec/sync/remote.yaml";
import type { Document } from "../../../../docs/spec/runtime/limits/documents.yaml";
import type {
  Predicted,
  Query,
  Started,
  Declared,
} from "../../../../docs/spec/runtime/limits/transactions.yaml";

import type { Commands } from "../../../../docs/spec/fields/kinds.yaml";
import type { Born } from "../../../../docs/spec/fields/log.yaml";
/** {@link Declared}, {@link Document}, {@link Query}, {@link Predicted}, {@link Born}, {@link Commands}, {@link Started} */
export const LIMITS_DECLARATION = {
  // docs/spec/runtime/limits/documents.yaml, Bounds
  documentBytes: 1_048_576,
  documentNesting: 16,
  valueNesting: 64,
  objectFields: 1024,
  arrayItems: 8192,
  fieldNameLength: 1024,
  identifierLength: 64,
  shortestId: 31,
  longestId: 37,
  // docs/spec/runtime/limits/transactions.yaml, Declared
  documentsRead: 32_000,
  bytesRead: 16_777_216,
  indexRanges: 4096,
  documentsWritten: 16_000,
  bytesWritten: 16_777_216,
  functionsScheduled: 1000,
  scheduledArgumentBytes: 16_777_216,
  // docs/spec/runtime/limits/transactions.yaml, Declared
  filesWritten: 10,
  fileWriteBytes: 16_777_216,
  filesRead: 10,
  fileReadBytes: 16_777_216,
  // docs/spec/runtime/limits/transactions.yaml, Declared
  functionArgumentBytes: 16_777_216,
  // docs/spec/runtime/limits/transactions.yaml, Results
  functionResultBytes: 16_777_216,
  // docs/spec/sync/pages.yaml, Chunked
  runtimeMemoryBytes: 67_108_864,
  // docs/spec/runtime/limits/transactions.yaml, Declared
  searchResults: 1024,
  searchFilters: 8,
  // docs/spec/search/vector.yaml, Surface, Filter, Defined
  vectorResults: 256,
  vectorResultsDefault: 10,
  vectorFilterPairs: 64,
  vectorDimensionsMin: 2,
  vectorDimensionsMax: 4096,
  vectorFilterFields: 16,
  // docs/spec/runtime/limits/transactions.yaml, Settle
  settleDocumentsRead: 1,
  settleBytesRead: 256,
  settleIndexRanges: 6,
  staleIndexRanges: 3,
  callIndexRanges: 17,
  // docs/spec/runtime/limits/transactions.yaml, Page, Query
  pageDocumentsRead: 2,
  pageBytesRead: 512,
  pageIndexRanges: 24,
  // docs/spec/runtime/limits/transactions.yaml, Declared
  startIndexRanges: 17,
  stampIndexRanges: 31,
  stampDocumentsWritten: 2,
  stampBytesWritten: 1024,
  replayDocumentsRead: 2,
  replayBytesRead: 512,
  replayDocumentsWritten: 2,
  replayBytesWritten: 4096,
  insertBytesWritten: 512,
  mintBytes: 2304,
  fieldDocumentsRead: 5,
  fieldBytesRead: 4096,
  fieldDocumentsWritten: 4,
  fieldBytesWritten: 2048,
  lineageBytesRead: 512,
  componentRowBytes: 256,
  loadIndexRanges: 12,
  foldIndexRanges: 12,
  bornIndexRanges: 5,
  bornContainerIndexRanges: 9,
  addressIndexRanges: 1,
  viewIndexRanges: 17,
  viewContainerIndexRanges: 3,
  mintPage: 32,
  stepArgumentBytes: 256,
  uploadBytesRead: 512,
  insertDocumentsWritten: 1,
  heldBytesRead: 1280,
  heldDocumentsWritten: 2,
  heldBytesWritten: 512,
  heldRowIndexRanges: 1,
  heldFieldDocumentsRead: 13,
  heldFieldBytesRead: 4096,
  heldFieldDocumentsWritten: 4,
  heldFieldBytesWritten: 2048,
  // docs/spec/runtime/limits/transactions.yaml, Record
  recordCommands: 256,
  // docs/spec/runtime/limits/transactions.yaml, Started
  settleContexts: 2,
  // docs/spec/runtime/limits/transactions.yaml, Sequencer
  sequencerBatch: 32,
  sequencerRelay: 2000,
  sequencerRunning: 8,
  snapshotPages: 256,
  snapshotBytes: 131_072,
  copyRebase: 4096,
  copySpan: 16,
} as const;

/** {@link Clocked} */
export const CLOCKS_DECLARATION = {
  clientMs: 100,
  firstMs: 1000,
  longestMs: 16_000,
  silenceMs: 60_000,
  closes: {
    InternalServerError: 1000,
    SubscriptionsWorkerFullError: 3000,
    TooManyConcurrentRequests: 3000,
    CommitterFullError: 3000,
    AwsTooManyRequestsException: 3000,
    ExecuteFullError: 3000,
    SystemTimeoutError: 3000,
    ExpiredInQueue: 3000,
    VectorIndexesUnavailable: 1000,
    SearchIndexesUnavailable: 1000,
    TableSummariesUnavailable: 1000,
    VectorIndexTooLarge: 3000,
    TextIndexTooLarge: 3000,
    TooManyWritesInTimePeriod: 3000,
  },
} as const;
