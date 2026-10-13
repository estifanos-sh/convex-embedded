import { Hasher, Hex } from "../lib/digest";
import { Domain } from "../lib/domain";
import { EmbeddedInvalidArgumentError } from "../lib/error";

/** The key of the partition an authenticated identity's data lives in, from its token identifier. */
export function identityKey(tokenIdentifier: string): string {
  const bytes = new TextEncoder().encode(tokenIdentifier);
  if (new TextDecoder().decode(bytes) !== tokenIdentifier)
    throw new EmbeddedInvalidArgumentError("a token identifier is not well-formed text");
  return `ik_${Hex.encode(new Hasher(Domain.AUTHENTICATED_IDENTITY).bytes(bytes).finish())}`;
}
