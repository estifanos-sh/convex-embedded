import type {
  SignInWithUsernamePasskeyResult,
  UsernamePasskeyAutofillError,
} from "@convex-dev/auth/methods/username-passkey/react-custom";

import { UNSAID } from "./sentences.ts";

/** A sign-in refused, by Convex Auth's `userError`: the deployment's, or the ceremony's own. */
export type Refused =
  | Extract<SignInWithUsernamePasskeyResult, { status: "error" }>["userError"]
  | UsernamePasskeyAutofillError;

/** What a refused sign-in says to a person, `null` for one they need not hear of. */
export function explain(refused: Refused): string | null {
  switch (refused.error) {
    case "ALREADY_PENDING":
      return null;
    case "USERNAME_TOO_SHORT":
      return `A username has at least ${refused.minimumLength} characters.`;
    case "USERNAME_TOO_LONG":
      return `A username has at most ${refused.maximumLength} characters.`;
    case "USERNAME_HAS_SURROUNDING_WHITESPACE":
      return "A username can't start or end with a space.";
    case "USERNAME_HAS_INVALID_CHARACTERS":
      return "That username has characters a username can't have.";
    case "USERNAME_TAKEN":
      return "That username is taken. Try another one.";
    case "CHALLENGE_EXPIRED":
      return "Signing in took too long. Try again.";
    case "UNKNOWN_CREDENTIAL":
      return "This passkey isn't registered here.";
    case "PROTOCOL_ERROR":
      return "This passkey request couldn't be verified. Try again.";
    case "PASSKEY_ALREADY_REGISTERED":
      return "This device already holds a passkey for this site. Sign in with it instead.";
    case "CEREMONY_ABORTED":
      return "Signing in was cancelled. Try again.";
    case "WEBAUTHN_UNSUPPORTED":
      return "This device doesn't support passkeys.";
    case "OTHER_ERROR":
      return UNSAID;
    default:
      refused satisfies never;
      return null;
  }
}

/**
 * The typed code under a refusal the ceremony could not name (`OTHER_ERROR`), read off the error it
 * caught: an `EmbeddedError`'s code, or the code a `ConvexError`'s data names. Its line says only
 * "That didn't work", so the code goes under Details.
 */
export function decodeCode(refused: Refused): string | undefined {
  if (refused.error !== "OTHER_ERROR") return undefined;
  const cause = refused.cause;
  if (typeof cause !== "object" || cause === null) return undefined;
  if ("code" in cause && typeof cause.code === "string") return cause.code;
  if (!("data" in cause)) return undefined;
  const data = cause.data;
  return typeof data === "object" &&
    data !== null &&
    "code" in data &&
    typeof data.code === "string"
    ? data.code
    : undefined;
}
