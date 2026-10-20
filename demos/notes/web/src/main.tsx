import "./style.css";

import { ConvexProvider } from "convex/react";
import { createRoot } from "react-dom/client";

import { App } from "./app";
import { client, clientReady } from "./lib/client";
import "./probe";
import { DemoErrorBoundary, isPageTeardownFailure, reportStartupFailure } from "./startup-error";

const app = document.querySelector<HTMLDivElement>("#app");
if (!app) throw new Error("Missing #app mount point.");

createRoot(app).render(
  <DemoErrorBoundary>
    <ConvexProvider client={client}>
      <App />
    </ConvexProvider>
  </DemoErrorBoundary>,
);

void clientReady.catch((error) => {
  if (isPageTeardownFailure(error)) return;
  reportStartupFailure(error);
  console.error("Convex Embedded failed to open.", error);
});

if (import.meta.env.DEV) {
  void import("@estifanos-sh/convex-embedded/devtools").then(({ EmbeddedDevtools }) => {
    EmbeddedDevtools.open(client, { defaultOpen: false });
  });
}
