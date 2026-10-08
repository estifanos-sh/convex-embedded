import { CommitTsPlaceholder, jsonToConvex } from "convex/values";

import { EmbeddedInvariantError } from "./error";

// Convex decodes every `$commitTs` to one shared instance; identity comparisons rely on that.
const placeholder = jsonToConvex({ $commitTs: null });
if (!(placeholder instanceof CommitTsPlaceholder)) {
  throw new EmbeddedInvariantError("convex/values did not decode $commitTs to its placeholder");
}
export const commitTsPlaceholder: CommitTsPlaceholder = placeholder;
