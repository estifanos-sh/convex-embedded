import { EmbeddedInvariantError } from "../lib/error";

export function missing(): never {
  throw new EmbeddedInvariantError("sequence: an index past its array");
}
