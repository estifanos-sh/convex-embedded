import { memo, useState, useSyncExternalStore, type ReactElement } from "react";
import { LogIn, LogOut, UserRound } from "lucide-react";

import type { Session, SessionState } from "./lib/session";

/** Signs the device in under a name, or shows who it is signed in as. */
export const SignInBar = memo(function SignInBar(props: { session: Session }): ReactElement {
  const { session } = props;
  const state = useSession(session);
  const [draft, setDraft] = useState("");

  if (state.name !== null) {
    return (
      <div className="signIn" data-auth={state.accepted ? "accepted" : "pending"}>
        <UserRound className="shrink-0" size={14} />
        <span className="signInName" title={state.accepted ? "Signed in" : "Signing in"}>
          {state.name}
        </span>
        <small>{state.accepted ? "signed in" : "signing in…"}</small>
        <button
          className="iconButton"
          type="button"
          aria-label="Sign out"
          title="Sign out"
          onClick={() => session.signOut()}
        >
          <LogOut size={14} />
        </button>
      </div>
    );
  }
  return (
    <form
      className="signIn"
      data-auth="signed-out"
      onSubmit={(event) => {
        event.preventDefault();
        session.signIn(draft);
        setDraft("");
      }}
    >
      <UserRound className="shrink-0" size={14} />
      <input
        aria-label="Your name"
        placeholder="Your name"
        maxLength={40}
        value={draft}
        onChange={(event) => setDraft(event.currentTarget.value)}
      />
      <button
        className="iconButton"
        type="submit"
        aria-label="Sign in"
        title="Sign in"
        disabled={draft.trim() === ""}
      >
        <LogIn size={14} />
      </button>
    </form>
  );
});

export function useSession(session: Session): SessionState {
  return useSyncExternalStore(session.subscribe, () => session.state);
}
