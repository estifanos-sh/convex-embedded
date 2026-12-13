import { InMemoryStorage } from "@convex-dev/auth/browser";
import { ConvexAuthProvider } from "@convex-dev/auth/react";
import { ConvexReactClient } from "convex/react";
import { useEffect, useRef, useState, type ReactElement } from "react";

import { api } from "~convex/_generated/api";

import { decodeBundle, type Bundle, type Cli } from "./lib/cli";
import { SignIn } from "./sign-in";
import { Loading } from "./ui";

/**
 * Signing a terminal in (`?cli=<port>&state=<nonce>`): the passkey ceremony runs under a session
 * of its own, held in memory under the `cli` namespace, and the bundle it mints goes to the
 * terminal's callback as a top-level form POST, `state` echoed and `session` the bundle's JSON.
 * The browser's own session is never read or changed, and a refusal posts nothing.
 */
export function CliSignIn(props: { cli: Cli }): ReactElement {
  const [client] = useState(() => new ConvexReactClient(import.meta.env.VITE_CONVEX_URL));
  const [storage] = useState(() => new InMemoryStorage());
  const [minted, setMinted] = useState<Bundle | null>(null);
  useEffect(() => () => void client.close(), [client]);
  return (
    <ConvexAuthProvider
      client={client}
      storage={storage}
      storageNamespace="cli"
      api={{
        refreshSession: api.auth.refreshSession,
        signOut: api.auth.signOut,
        isAuthenticated: api.auth.isAuthenticated,
      }}
      ambientSignIns={[]}
    >
      {minted === null ? (
        <SignIn
          heading="Signing in your terminal"
          onSignedIn={(result) => setMinted(decodeBundle(result.tokens) ?? null)}
        />
      ) : (
        <Handoff cli={props.cli} session={minted} />
      )}
    </ConvexAuthProvider>
  );
}

/** Posts the session to the terminal once, as the page navigates there. */
function Handoff(props: { cli: Cli; session: Bundle }): ReactElement {
  const form = useRef<HTMLFormElement>(null);
  useEffect(() => form.current?.submit(), []);
  return (
    <>
      <Loading />
      <form
        ref={form}
        hidden
        method="post"
        action={`http://127.0.0.1:${String(props.cli.port)}/callback`}
      >
        <input type="hidden" name="state" value={props.cli.state} />
        <input type="hidden" name="session" value={JSON.stringify(props.session)} />
      </form>
    </>
  );
}
