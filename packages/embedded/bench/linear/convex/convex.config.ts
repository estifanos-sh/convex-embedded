import { defineApp } from "convex/server";
import embedded from "@estifanos-sh/convex-embedded/convex.config";

/** The bench's application, as `tool bench --venue backend` deploys it to a backend of its own. */
const app = defineApp();
app.use(embedded);

export default app;
