/**
 * `node bench/declared.ts <platform.mjs>`: the build over an application declaring a literal of
 * `Infinity`, `-Infinity` or `NaN` in a table the deployment is pushed, in a function's arguments or
 * in its returns is refused `EMBEDDED_DEFINITION` in convex-backend's words, as the deployment
 * refuses its push; the same application declaring `-0`, or a non-finite literal only in a table the
 * device alone holds, builds (docs/spec/runtime/bundler.yaml, Finite). Its projects are written
 * under the run's temporary directory, which lies in the checkout so their packages resolve.
 */
import { spawnSync } from "node:child_process";
import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";

const [platform] = process.argv.slice(2);
if (platform === undefined) throw new Error("usage: node bench/declared.ts <platform.mjs>");

const REFUSED = "Infinite or NaN values are not supported in literal validators.";
type Site = "schema" | "args" | "returns" | "replicated" | "device";

/** What holds the literal itself: the validator alone, or a function handle's `args` or `returns`. */
const HELD = {
  value: (literal: string): string => `v.literal(${literal})`,
  "handle args": (literal: string): string => `v.function({ args: { h: v.literal(${literal}) } })`,
  "handle returns": (literal: string): string => `v.function({ returns: v.literal(${literal}) })`,
};
type Held = keyof typeof HELD;

/** An application declaring `literal` at `site` in `held`, under each validator that holds another. */
const application = (site: Site, literal: string, held: Held): Readonly<Record<string, string>> => {
  const at = (declared: Site): string =>
    `v.array(v.record(v.string(), v.union(v.null(), ${HELD[held](site === declared ? literal : "0")})))`;
  return {
    "schema.ts": `import { defineEmbeddedSchema, localTable } from "@estifanos-sh/convex-embedded/schema";
import { defineTable } from "convex/server";
import { v } from "convex/values";

export default defineEmbeddedSchema({
  rows: defineTable({ x: v.optional(${at("schema")}) }),
  held: localTable({ x: ${at("device")} }),
});
`,
    "embedded.ts": "export {};\n",
    "probe.ts": `import { mutationGeneric } from "convex/server";
import { v } from "convex/values";

export const run = mutationGeneric({
  args: { x: ${at("args")} },
  returns: ${at("returns")},
  handler: () => [],
});
`,
    "synced.ts": `import { v } from "convex/values";
import { replicated } from "./_embedded/synced";

export const run = replicated.mutation({
  args: { x: ${at("replicated")} },
  handler: () => null,
});
`,
  };
};

type Case = readonly [site: Site, literal: string, refused: boolean, held?: Held];

const CASES: readonly Case[] = [
  ...["Infinity", "-Infinity", "NaN"].flatMap((literal) =>
    (["schema", "args", "returns", "replicated"] as const).map((site): Case => [
      site,
      literal,
      true,
    ]),
  ),
  ["schema", "-0", false],
  ["args", "-0", false],
  ["returns", "-0", false],
  ["replicated", "-0", false],
  ["device", "NaN", false],
  ...(["schema", "args"] as const).flatMap((site): Case[] => [
    [site, "Infinity", true, "handle args"],
    [site, "NaN", true, "handle returns"],
    [site, "-0", false, "handle args"],
    [site, "-0", false, "handle returns"],
  ]),
];

const answered: Record<string, string> = {};
let pass = true;
const projects = mkdtempSync(join(tmpdir(), "declared-"));
try {
  for (const [at, [site, literal, refused, held = "value"]] of CASES.entries()) {
    const root = join(projects, String(at));
    mkdirSync(join(root, "convex"), { recursive: true });
    for (const [file, source] of Object.entries(application(site, literal, held)))
      writeFileSync(join(root, "convex", file), source);
    const built = spawnSync(process.execPath, [platform, "sources", root], { encoding: "utf8" });
    const output = `${built.stdout}${built.stderr}`;
    const answer =
      built.status === 0
        ? "built"
        : output.includes("EMBEDDED_DEFINITION") && output.includes(REFUSED)
          ? "refused"
          : output.slice(-600);
    answered[`${site} ${held} ${literal}`] = answer;
    pass &&= answer === (refused ? "refused" : "built");
  }
} finally {
  rmSync(projects, { recursive: true, force: true });
}

process.stdout.write(
  `gate ${JSON.stringify({
    gate: "declared literals, build: a non-finite literal the deployment would be pushed is refused EMBEDDED_DEFINITION in Convex's words, -0 and a device-only table's build",
    pass,
    answered,
  })}\n`,
);
process.exitCode = pass ? 0 : 1;
