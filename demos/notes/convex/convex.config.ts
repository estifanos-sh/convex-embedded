import { defineApp } from "convex/server";
import { v } from "convex/values";
import auth from "@convex-dev/auth/convex.config.js";
import authPasskey from "@convex-dev/auth/components/passkey/convex.config.js";
import authUsername from "@convex-dev/auth/components/username/convex.config.js";
import embedded from "@estifanos-sh/convex-embedded/convex.config";
import staticHosting from "@convex-dev/static-hosting/convex.config";
import shardedCounter from "@convex-dev/sharded-counter/convex.config";

const app = defineApp({
  env: {
    // The passkeys' relying party (`auth.ts`): its domain, and the origins a ceremony may come
    // from, comma-separated. Unset, the Vite dev server's.
    RP_ID: v.optional(v.string()),
    RP_ORIGINS: v.optional(v.string()),
    // The apps the passkeys' domain vouches for (`http.ts`, `/.well-known`).
    APPLE_TEAM_ID: v.optional(v.string()),
    // `<package>=<SHA-256 fingerprint>` pairs, comma-separated: a package signed by several
    // certificates is named once for each.
    ANDROID_APPS: v.optional(v.string()),
  },
});
app.use(embedded);
app.use(staticHosting, { name: "staticHosting" });
app.use(auth);
app.use(authPasskey);
app.use(authUsername);
// Each page's visits (`pages.ts`, `visit`): a hosted component, which only the deployment runs.
app.use(shardedCounter);

export default app;
