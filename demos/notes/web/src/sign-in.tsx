import { useState, useSyncExternalStore, type ReactElement } from "react";

import { Icon } from "./icon";
import type { Session, SessionState } from "./lib/session";

/**
 * Signing in by name: the demo mints its own token for the name (`lib/signin.ts`), which the
 * deployment verifies against the key in `convex/auth.config.ts`.
 */
export function SignIn(props: { session: Session }): ReactElement {
  const [draft, setDraft] = useState("");
  return (
    <main className="signIn">
      <form
        className="signInCard"
        onSubmit={(event) => {
          event.preventDefault();
          props.session.signIn(draft);
        }}
      >
        <Icon name="page" size={48} className="accent" />
        <h1 className="signInTitle">Notes</h1>
        <p className="body">Your pages, on every device, online or not.</p>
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
        <p className="footnote">Use the same name on another device to add it to your account.</p>
      </form>
    </main>
  );
}

export function useSession(session: Session): SessionState {
  return useSyncExternalStore(session.subscribe, () => session.state);
}
