import "./style.css";

import { ConvexProvider } from "convex/react";
import { createRoot } from "react-dom/client";

import { App } from "./app";
import { client } from "./lib/client";
import "./probe";
import { DemoErrorBoundary } from "./startup-error";

const app = document.querySelector<HTMLDivElement>("#app");
if (!app) throw new Error("Missing #app mount point.");

createRoot(app).render(
  <DemoErrorBoundary>
    <ConvexProvider client={client}>
      <App />
    </ConvexProvider>
  </DemoErrorBoundary>,
);

if (import.meta.env.DEV) {
  void import("@estifanos-sh/convex-embedded/devtools").then(({ EmbeddedDevtools }) => {
    EmbeddedDevtools.open(client, { defaultOpen: false });
  });
}
