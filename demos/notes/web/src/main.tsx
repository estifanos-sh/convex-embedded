import "./index.css";
import "./style.css";

import { ConvexAuthProvider } from "@convex-dev/auth/react";
import { createRoot } from "react-dom/client";

import { api } from "~convex/_generated/api";

import { App } from "./app";
import { CliSignIn } from "./cli";
import { decodeCli } from "./lib/cli";
import { client } from "./lib/client";
import { Viewport } from "./lib/viewport";
import { DemoErrorBoundary } from "./startup-error";

const app = document.querySelector<HTMLDivElement>("#app");
if (!app) throw new Error("Missing #app mount point.");

const cli = decodeCli(location.search);

createRoot(app).render(
  <DemoErrorBoundary>
    {cli !== undefined ? (
      <CliSignIn cli={cli} />
    ) : (
      <ConvexAuthProvider
        client={client}
        api={{
          refreshSession: api.auth.refreshSession,
          signOut: api.auth.signOut,
          isAuthenticated: api.auth.isAuthenticated,
        }}
        ambientSignIns={[]}
      >
        <App viewport={new Viewport()} />
      </ConvexAuthProvider>
    )}
  </DemoErrorBoundary>,
);

if (import.meta.env.DEV) {
  void import("./probe");
  void import("@estifanos-sh/convex-embedded/devtools").then(({ EmbeddedDevtools }) => {
    EmbeddedDevtools.open(client, { defaultOpen: false });
  });
}
