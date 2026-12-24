/**
 * `node bench/declared.ts <platform.mjs>`: the build over an application declaring a literal of
 * `Infinity`, `-Infinity` or `NaN` in a table the deployment is pushed, in a function's arguments or
 * in its returns is refused `EMBEDDED_DEFINITION` in convex-backend's words, as the deployment
 * refuses its push; the same application declaring `-0`, or a non-finite literal only in a table the
 * device alone holds, builds (docs/spec/runtime/bundler.yaml, Finite). A replicated module is
 * refused when it, or a file it imports, writes from inside a function what is declared outside every
 * one, and builds when it only reads it, fills it as it is evaluated or writes a local of the same
 * name (Stateless); beside each, a device-only module that counts its calls is no reason to refuse. Its projects are written under the run's temporary directory, which lies in the checkout so their packages resolve.
 */
import { spawnSync } from "node:child_process";
import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";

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

const REUSED = "export const experimental_reuseContext = true;";

/** An application whose replicated module `synced.ts` declares `outside` and runs `inside`. */
const keeping = (
  outside: string,
  inside: string,
  reused: string,
  helper: string,
): Readonly<Record<string, string>> => ({
  "schema.ts": `import { defineEmbeddedSchema, replicatedTable } from "@estifanos-sh/convex-embedded/schema";
import { v } from "convex/values";

export default defineEmbeddedSchema({ rows: replicatedTable({ user: v.string() }) });
`,
  "embedded.ts": "export {};\n",
  "lib/helper.ts": `${helper}\n`,
  "../local/held.ts": `import { local } from "../convex/_embedded/local";

let calls = 0;

export const count = local.query({ args: {}, handler: () => (calls += 1) });
`,
  "synced.ts": `import { v } from "convex/values";
import { replicated } from "./_embedded/synced";
import * as helper from "./lib/helper";
import { shared } from "./lib/helper";

${reused}
${outside}

export const run = replicated.query({
  args: { user: v.string() },
  handler: (ctx, { user }) => { ${inside} return String([helper, shared].length) + user; },
});
`,
});

type Kept = readonly [
  name: string,
  write: string | undefined,
  outside: string,
  inside: string,
  reused?: string,
  helper?: string,
];

const SHARED = "export const shared: Record<string, string> = {};";
const FILLED = `${SHARED}
const seen = new Map<string, number>();
export const note = (user: string) => { seen.set(user, 1); };`;

/** `write` names what the refusal must: the file, the line and the binding. */
const KEPT: readonly Kept[] = [
  ["a counter", "synced.ts:11 changes `calls`", "let calls = 0;", "calls += 1;"],
  ["an increment", "synced.ts:11 changes `calls`", "let calls = 0;", "calls++;"],
  ["a destructured write", "synced.ts:11 changes `last`", 'let last = "";', "[last] = [user];"],
  [
    "a loop's write",
    "synced.ts:11 changes `last`",
    'let last = "";',
    "for (last of [user]) break;",
  ],
  [
    "a map",
    "synced.ts:11 changes `seen`",
    "const seen = new Map<string, number>();",
    "seen.set(user, 1);",
  ],
  ["a set", "synced.ts:11 changes `seen`", "const seen = new Set<string>();", "seen.add(user);"],
  ["an array", "synced.ts:11 changes `seen`", "const seen: string[] = [];", "seen.push(user);"],
  [
    "a record's field",
    "synced.ts:11 changes `last`",
    'const last = { user: "" };',
    "last.user = user;",
  ],
  [
    "a record's deleted field",
    "synced.ts:11 changes `last`",
    "const last: Record<string, string> = {};",
    "delete last[user];",
  ],
  [
    "an assigned record",
    "synced.ts:11 changes `last`",
    'const last = { user: "" };',
    "Object.assign(last, { user });",
  ],
  ["an import's field", "synced.ts:11 changes `shared`", "", "shared[user] = user;"],
  [
    "a global's field",
    "synced.ts:11 changes `globalThis`",
    "",
    "Reflect.get(globalThis, user); (globalThis as Record<string, unknown>)[user] = user;",
  ],
  [
    "a nested function's write",
    "synced.ts:7 changes `calls`",
    "let calls = 0; const count = () => { calls += 1; };",
    "count();",
  ],
  [
    "an imported file's write",
    "lib/helper.ts:3 changes `seen`",
    "",
    "helper.note(user);",
    REUSED,
    FILLED,
  ],
  [
    "a counter in a module without the export",
    "synced.ts:11 changes `calls`",
    "let calls = 0;",
    "calls += 1;",
    "",
  ],
  [
    "a map a block names again",
    "synced.ts:11 changes `seen`",
    "const seen = new Map<string, number>();",
    "if (user) { const seen = new Map<string, number>(); void seen; } seen.set(user, 1);",
  ],
  [
    "a counter a loop names again",
    "synced.ts:11 changes `calls`",
    "let calls = 0;",
    "for (const calls of [user]) void calls; for (let calls = 0; calls < 1; calls++); calls += 1;",
  ],
  [
    "a binding a catch names again",
    "synced.ts:11 changes `last`",
    'let last: unknown = "";',
    "try { void user; } catch (last) { void last; } last = user;",
  ],
  [
    "a counter a switch names again",
    "synced.ts:11 changes `calls`",
    "let calls = 0;",
    "switch (user) { case '': { break; } default: let calls = 0; void calls; } calls += 1;",
  ],
  [
    "a class's field",
    "synced.ts:7 changes `calls`",
    "let calls = 0; class Reader { at = calls++; }",
    "void new Reader();",
  ],
  [
    "a class's static field",
    undefined,
    "let calls = 0; class Reader { static at = calls++; }",
    "void Reader.at;",
  ],
  [
    "a block's local of an outer name",
    undefined,
    "const seen: string[] = []; void seen;",
    "if (user) { const seen: string[] = []; seen.push(user); }",
  ],
  [
    "a block's var of an outer name",
    undefined,
    "const seen: string[] = []; void seen;",
    "if (user) { var seen: string[] = []; } seen?.push(user);",
  ],
  [
    "a loop's local of an outer name",
    undefined,
    "let calls: unknown = 0; void calls;",
    "for (let calls = 0; calls < 1; calls++); try { void user; } catch (calls) { calls = user; }",
  ],
  ["a function's own counter", undefined, "", "let calls = 0; calls += 1;"],
  [
    "a local of an outer name",
    undefined,
    "const seen: string[] = []; void seen;",
    "const seen: string[] = []; seen.push(user);",
  ],
  [
    "a parameter of an outer name",
    undefined,
    "const seen: string[] = []; const fill = (seen: string[]) => { seen.push(''); };",
    "fill([user]);",
  ],
  ["a constant read", undefined, "const seen = new Map([['', 1]]);", "seen.get(user);"],
  [
    "a table its evaluation fills",
    undefined,
    "const seen = new Map<string, number>(); ['a'].forEach((key, at) => { seen.set(key, at); }); (() => { seen.set('b', 1); })(); for (const key of ['c']) seen.set(key, 2);",
    "seen.get(user);",
  ],
];

/** What the build of an application of `files` under `root` prints, or "built". */
const build = (root: string, files: Readonly<Record<string, string>>): string => {
  for (const [file, source] of Object.entries(files)) {
    mkdirSync(dirname(join(root, "convex", file)), { recursive: true });
    writeFileSync(join(root, "convex", file), source);
  }
  mkdirSync(join(root, "local"), { recursive: true });
  const built = spawnSync(process.execPath, [platform, "sources", root, "--local", "local"], {
    encoding: "utf8",
  });
  return built.status === 0 ? "built" : `${built.stdout}${built.stderr}`;
};

/** Whether each case built, or was refused in its own words; an answer that is neither is kept. */
const gate = (
  name: string,
  cases: readonly (readonly [
    name: string,
    words: string | undefined,
    files: Readonly<Record<string, string>>,
  ])[],
): boolean => {
  const answered: Record<string, string> = {};
  const projects = mkdtempSync(join(tmpdir(), "declared-"));
  let pass = true;
  try {
    for (const [at, [named, words, files]] of cases.entries()) {
      const output = build(join(projects, String(at)), files);
      const refused =
        words !== undefined && output.includes("EMBEDDED_DEFINITION") && output.includes(words);
      answered[named] = refused ? "refused" : output.slice(-600);
      pass &&= words === undefined ? output === "built" : refused;
    }
  } finally {
    rmSync(projects, { recursive: true, force: true });
  }
  process.stdout.write(`gate ${JSON.stringify({ gate: name, pass, answered })}\n`);
  return pass;
};

const passed = [
  gate(
    "declared literals, build: a non-finite literal the deployment would be pushed is refused EMBEDDED_DEFINITION in Convex's words, -0 and a device-only table's build",
    CASES.map(([site, literal, refused, held = "value"]) => [
      `${site} ${held} ${literal}`,
      refused ? REFUSED : undefined,
      application(site, literal, held),
    ]),
  ),
  gate(
    "kept modules, build: a replicated module is refused EMBEDDED_DEFINITION when a function it reaches writes what is declared outside every function, and builds when none does",
    KEPT.map(([name, words, outside, inside, reused = REUSED, helper = SHARED]) => [
      name,
      words,
      keeping(outside, inside, reused, helper),
    ]),
  ),
];
process.exitCode = passed.every(Boolean) ? 0 : 1;
