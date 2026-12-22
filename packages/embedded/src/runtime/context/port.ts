import type { EnginePort } from "../engine";
import type { Asked } from "../../../../../docs/spec/runtime/shim.yaml";

/** {@link Asked} */
export const Op = {
  // docs/spec/runtime/shim.yaml, Asked; docs/spec/fields/disclosure.yaml, Unbuilt
  get: 0,
  // docs/spec/runtime/shim.yaml, Asked
  stream: 1,
  // docs/spec/runtime/shim.yaml, Asked, Ahead; docs/spec/fields/disclosure.yaml, Unbuilt
  next: 2,
  // docs/spec/runtime/shim.yaml, Asked
  cleanup: 3,
  // docs/spec/runtime/shim.yaml, Asked; docs/spec/fields/disclosure.yaml, Unbuilt
  page: 4,
  // docs/spec/runtime/shim.yaml, Asked
  count: 5,
  // docs/spec/runtime/shim.yaml, Asked
  normalize: 6,
  // docs/spec/runtime/shim.yaml, Asked
  identity: 7,
  // docs/spec/runtime/shim.yaml, Asked
  fileUrl: 8,
  // docs/spec/runtime/shim.yaml, Asked
  fileMetadata: 9,
  // docs/spec/runtime/shim.yaml, Asked
  functionMetadata: 11,
  // docs/spec/runtime/shim.yaml, Asked
  transactionMetrics: 12,
  // docs/spec/runtime/shim.yaml, Asked
  deploymentMetadata: 13,
  // docs/spec/runtime/shim.yaml, Asked
  snapshot: 14,
  // docs/spec/runtime/shim.yaml, Asked
  requestMetadata: 15,
  // docs/spec/runtime/shim.yaml, Asked
  insert: 16,
  // docs/spec/runtime/shim.yaml, Asked
  patch: 17,
  // docs/spec/runtime/shim.yaml, Asked
  replace: 18,
  // docs/spec/runtime/shim.yaml, Asked
  delete: 19,
  // docs/spec/runtime/shim.yaml, Asked
  schedule: 20,
  // docs/spec/runtime/shim.yaml, Asked
  cancel: 21,
  // docs/spec/runtime/shim.yaml, Asked
  fileDelete: 22,
  // docs/spec/runtime/shim.yaml, Asked
  uploadUrl: 23,
  // docs/spec/runtime/shim.yaml, Asked, Nested
  nest: 24,
  // docs/spec/runtime/shim.yaml, Asked, Nested
  unnest: 25,
  // docs/spec/runtime/shim.yaml, Asked, Nested
  rewind: 26,
  // docs/spec/runtime/shim.yaml, Asked
  log: 27,
  // docs/spec/runtime/shim.yaml, Asked
  revision: 32,
  // docs/spec/runtime/shim.yaml, Asked
  fileStore: 33,
  // docs/spec/runtime/shim.yaml, Asked
  fileGet: 34,
  // docs/spec/runtime/shim.yaml, Asked
  signJwt: 35,
  // docs/spec/runtime/shim.yaml, Asked, Own
  keys: 36,
  // docs/spec/runtime/shim.yaml, Asked; docs/spec/fields/sealed.yaml, Opened
  open: 37,
  // docs/spec/runtime/shim.yaml, Asked; docs/spec/fields/sealed.yaml, Opened
  opened: 38,
  // docs/spec/runtime/shim.yaml, Asked; docs/spec/runtime/dispatch.yaml, Fetched
  fileChunk: 39,
  // docs/spec/runtime/shim.yaml, Asked; docs/spec/mutations/replay.yaml, Deployment
  handle: 40,
  // docs/spec/runtime/shim.yaml, Asked; docs/spec/mutations/replay.yaml, Deployment
  audit: 41,
  // docs/spec/runtime/shim.yaml, Asked; docs/spec/sync/pages.yaml, Unreturned
  returned: 42,
} as const;

/** {@link Asked} */
export const Effect = {
  // docs/spec/runtime/shim.yaml, Asked, Fetched
  fetch: 0,
  // docs/spec/runtime/shim.yaml, Asked, Timed
  sleep: 1,
  // docs/spec/runtime/shim.yaml, Asked
  call: 2,
  // docs/spec/runtime/shim.yaml, Asked
  schedule: 3,
  // docs/spec/runtime/shim.yaml, Asked
  cancel: 4,
  // docs/spec/runtime/shim.yaml, Asked
  fileStore: 5,
  // docs/spec/runtime/shim.yaml, Asked
  fileGet: 6,
  // docs/spec/runtime/shim.yaml, Asked; docs/spec/runtime/dispatch.yaml, Fetched
  fileChunk: 7,
  // docs/spec/search/vector.yaml, Surface
  vectorSearch: 8,
} as const;

/** {@link Asked} */
export type Port = EnginePort;
