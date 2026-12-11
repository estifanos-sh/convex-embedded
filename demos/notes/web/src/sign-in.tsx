import { useSignInWithUsernamePasskey } from "@convex-dev/auth/methods/username-passkey/react";
import { useEffect, useState, type ReactElement } from "react";

import { api } from "~convex/_generated/api";

import { explain, type Refused } from "../../lib/passkey";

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
