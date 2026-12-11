import {
  useSignInWithUsernamePasskey,
  type SignInWithUsernamePasskeyResult,
  type UsernamePasskeyAutofillError,
} from "@convex-dev/auth/methods/username-passkey/react";
import { useEffect, useState, type ReactElement } from "react";

import { api } from "~convex/_generated/api";

type Refused =
  | Extract<SignInWithUsernamePasskeyResult, { status: "error" }>["userError"]
  | UsernamePasskeyAutofillError;

/**
 * Signing in with a username and a passkey (`convex/auth.ts`): a free username makes an account
 * with a new passkey, a taken one asks for its passkey, and the browser offers its stored passkeys
 * in the field itself. A browser's keys load once it is signed in, so its mark first shows on the
 * sidebar after this screen.
 */
export function SignIn(): ReactElement {
  const { signIn, pending, autofill } = useSignInWithUsernamePasskey(api.auth);
  const [draft, setDraft] = useState("");
  const [refused, setRefused] = useState<Refused | null>(null);
  const shown = refused ?? autofill.lastError;
  const message = shown === null ? null : explain(shown);
  useEffect(() => {
    document.title = "Sign in";
  }, []);
  return (
    <main className="signIn">
      <form
        className="signInForm"
        onSubmit={(event) => {
          event.preventDefault();
          setRefused(null);
          void signIn({ username: draft }).then((result) => {
            if (result.status === "error") setRefused(result.userError);
          });
        }}
      >
        <h1 className="largeTitle">Embedded</h1>
        <p className="lede">Your pages on every device, online or not.</p>
        <input
          className="input"
          aria-label="Username"
          placeholder="Username"
          autoComplete="username webauthn"
          autoFocus
          required
          disabled={pending}
          value={draft}
          onChange={(event) => setDraft(event.currentTarget.value)}
        />
        {message === null ? null : (
          <div className="banner" role="alert">
            <span className="bannerText">{message}</span>
          </div>
        )}
        <button
          className="button primary block"
          type="submit"
          disabled={pending || draft.trim() === ""}
        >
          {pending ? "Waiting for your passkey…" : "Continue with a passkey"}
        </button>
        <p className="footnote">
          A new username makes an account with a passkey on this device; a taken one asks for its
          passkey.
        </p>
      </form>
    </main>
  );
}

function explain(refused: Refused): string | null {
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
      return "That username was just taken. Try another one.";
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
      return "This browser doesn't support passkeys.";
    case "OTHER_ERROR":
      return "Something went wrong. Try again.";
    default:
      refused satisfies never;
      return null;
  }
}
