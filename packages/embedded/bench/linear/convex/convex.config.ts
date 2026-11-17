import { defineApp } from "convex/server";
import auth from "@convex-dev/auth/convex.config.js";
import authPassword from "@convex-dev/auth/components/password/convex.config.js";
import authUsername from "@convex-dev/auth/components/username/convex.config.js";
import embedded from "@estifanos-sh/convex-embedded/convex.config";

import idle from "./idle/convex.config";

/** The bench's application, as `run.ts --venue backend` deploys it to a backend of its own. */
const app = defineApp();
app.use(embedded);
app.use(idle);
app.use(auth);
app.use(authPassword);
app.use(authUsername);

export default app;
