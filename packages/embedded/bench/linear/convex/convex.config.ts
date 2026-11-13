import { defineApp } from "convex/server";
import embedded from "@estifanos-sh/convex-embedded/convex.config";

import idle from "./idle/convex.config";

/** The bench's application, as `run.ts --venue backend` deploys it to a backend of its own. */
const app = defineApp();
app.use(embedded);
app.use(idle);

export default app;
