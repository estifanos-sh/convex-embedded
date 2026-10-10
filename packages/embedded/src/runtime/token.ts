import { unbase64url } from "../lib/base64";

/** Who an auth token names: Convex derives an identity's `tokenIdentifier` from these two claims. */
export interface TokenSubject {
  readonly issuer: string;
  readonly subject: string;
}

/**
 * The `iss` and `sub` a JWT's payload claims, unverified, or `undefined` for anything else. Only
 * the deployment verifies a token; the device reads these claims to recognise an identity it has
 * already accepted, never to accept a new one.
 */
export function decodeTokenSubject(token: string | null | undefined): TokenSubject | undefined {
  const payload = token?.split(".")[1];
  if (payload === undefined) return undefined;
  let claims: unknown;
  try {
    claims = JSON.parse(unbase64url(payload));
  } catch {
    return undefined;
  }
  if (typeof claims !== "object" || claims === null) return undefined;
  if (!("iss" in claims) || !("sub" in claims)) return undefined;
  const { iss, sub } = claims;
  if (typeof iss !== "string" || typeof sub !== "string") return undefined;
  return Object.freeze({ issuer: iss, subject: sub });
}
