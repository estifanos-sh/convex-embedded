import { useEffect, useState, useSyncExternalStore, type ReactElement } from "react";

import type { Session, SessionState } from "./lib/session";

/**
 * Signing in by name: the demo mints its own token for the name (`lib/signin.ts`), which the
 * deployment verifies against the key in `convex/auth.config.ts`. A browser's keys load once it
 * is signed in, so its mark first shows on the sidebar after this screen.
 */
export function SignIn(props: { session: Session }): ReactElement {
  const [draft, setDraft] = useState("");
  useEffect(() => {
    document.title = "Sign in";
  }, []);
  return (
    <main className="signIn">
      <form
        className="signInForm"
        onSubmit={(event) => {
          event.preventDefault();
          props.session.signIn(draft);
        }}
      >
        <h1 className="largeTitle">Sign in</h1>
        <p className="lede">Your pages on every device, online or not.</p>
        <input
          className="input"
          aria-label="Your name"
          placeholder="Your name"
          autoFocus
          maxLength={40}
          value={draft}
          onChange={(event) => setDraft(event.currentTarget.value)}
        />
        <button className="button primary block" type="submit" disabled={draft.trim() === ""}>
          Continue
        </button>
        <p className="footnote">Signing in with the same name on another device lets you add it.</p>
      </form>
    </main>
  );
}

export function useSession(session: Session): SessionState {
  return useSyncExternalStore(session.subscribe, () => session.state);
}
