import type { ConvexEmbeddedClientOptions } from "@estifanos-sh/convex-embedded/browser";

import { Telemetry } from "../../../lib/telemetry";

const deployment: string = import.meta.env.VITE_CONVEX_URL;
const site: string | undefined = import.meta.env.VITE_CONVEX_SITE_URL;

/** The device a tab's spans name: one per browser profile, kept in its storage. */
const device = localStorage.getItem("notes.device") ?? crypto.randomUUID();
localStorage.setItem("notes.device", device);

const telemetry =
  site === undefined
    ? undefined
    : new Telemetry(site, { platform: "web", device, build: import.meta.env.MODE, deployment });
document.addEventListener("visibilitychange", () => {
  if (document.visibilityState === "hidden") telemetry?.flush();
});

/** The client's options: its spans go to the deployment's `/telemetry` when the build names a site. */
export const options: ConvexEmbeddedClientOptions = telemetry ? { otel: telemetry } : {};
