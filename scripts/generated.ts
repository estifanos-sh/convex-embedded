// Writes each application's checked-in embedded contract through the built package's bundler, as
// the application's own build writes it. The applications arrive as JSON: each one's root, its
// Convex directory, its device-only directories and the schema module its build passes the plugin.
import { Bundle, Project } from "@estifanos-sh/convex-embedded/bundler";
import { runnerImport } from "vite-plus";

interface Application {
  root: string;
  convexDir: string;
  local: string[];
  schema: string;
}

const applications: Application[] = JSON.parse(process.argv[2]);
for (const { root, convexDir, local, schema } of applications) {
  const { module } = await runnerImport<{ default: { analysis: Project["analysis"] } }>(schema, {
    configFile: false,
    logLevel: "silent",
    root,
  });
  const project = new Project({ analysis: module.default.analysis, convexDir, local, root });
  const bundle = await Bundle.open(project);
  if (process.env.CONVEX_EMBEDDED_PACKER) await bundle.compile();
  await bundle.generated.write();
}
