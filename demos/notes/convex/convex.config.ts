import { defineApp } from "convex/server";
import embedded from "@estifanos-sh/convex-embedded/convex.config";
import staticHosting from "@convex-dev/static-hosting/convex.config";

const app = defineApp();
app.use(embedded, { httpPrefix: "/embedded/" });
app.use(staticHosting, { name: "staticHosting" });

export default app;
