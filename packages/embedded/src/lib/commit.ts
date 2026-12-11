import { CommitTsPlaceholder, jsonToConvex } from "convex/values";

import { EmbeddedInvariantError } from "./error";

// docs/spec/mutations/commit/timestamps.yaml, Shared
const placeholder = jsonToConvex({ $commitTs: null });
if (!(placeholder instanceof CommitTsPlaceholder)) {
  throw new EmbeddedInvariantError("convex/values did not decode $commitTs to its placeholder");
}
export const commitTsPlaceholder: CommitTsPlaceholder = placeholder;
