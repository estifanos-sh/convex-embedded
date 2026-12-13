import { ConvexAuthProvider } from "@convex-dev/auth/react";
import { createCliRenderer } from "@opentui/core";
import { createRoot } from "@opentui/react";

import { api } from "../../convex/_generated/api.ts";
import { App } from "./app.tsx";
import { callback, client, deployment, peers, tokens } from "./lib/client.ts";

if (deployment === undefined) {
  process.stderr.write(
    "Set NOTES_CONVEX_URL to the notes deployment, or run from the repository with its .env.local.\n",
  );
  process.exit(1);
}

const renderer = await createCliRenderer({
  exitOnCtrlC: true,
  consoleMode: "disabled",
  onDestroy: () => {
    callback.close();
    // The peer session holds the store's links; it lets go of them before the store closes.
    void peers
      .close()
      .then(() => client.close())
      .finally(() => process.exit(0));
  },
});

createRoot(renderer).render(
  <ConvexAuthProvider
    client={client}
    storage={tokens}
    api={{
      refreshSession: api.auth.refreshSession,
      signOut: api.auth.signOut,
      isAuthenticated: api.auth.isAuthenticated,
    }}
    ambientSignIns={[]}
  >
    <App />
  </ConvexAuthProvider>,
);
