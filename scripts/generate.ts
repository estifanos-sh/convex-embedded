// Regenerates everything derived from the package's source: the contract identities and every
// output they write, the component API (Convex codegen against a private backend), `dist`, and
// each application's checked-in `embedded.generated.ts` and `embeddedSearch.ts`.
//
//   node scripts/generate.ts                 regenerate; print what was rewritten
//   node scripts/generate.ts --check         fail if any contract output drifted from its sources
//   node scripts/generate.ts --ids [a.json…] print the identities, of the source or of declarations
import { execFileSync } from "node:child_process";
import { createHash } from "node:crypto";
import {
  existsSync,
  mkdirSync,
  readFileSync,
  readdirSync,
  utimesSync,
  writeFileSync,
} from "node:fs";
import { join, relative, resolve } from "node:path";

import { Backend } from "./backend.ts";
import { Contract, stage } from "./contract/contract.ts";
import { Declaration } from "./contract/declaration.ts";
import { bin, surfaces } from "./contract/surfaces.ts";

const root = resolve(import.meta.dirname, "..");
const pkg = join(root, "packages/embedded");
const target = resolve(root, process.env.CARGO_TARGET_DIR ?? "target");
const vp = process.env.CONVEX_EMBEDDED_VP ?? bin(root, "vp");

// Each application with a checked-in `embedded.generated.ts`, laid out as its build's plugin lays
// it out: its root, Convex directory, device-only directory and schema module.
const APPLICATIONS = [
  ["demos/browser/vite", "demos/app/convex", "demos/app/local", "demos/app/convex/schema.ts"],
  [
    "demos/quickstart",
    "demos/quickstart/convex",
    "demos/quickstart/local",
    "demos/quickstart/convex/schema.ts",
  ],
  [
    "packages/embedded",
    "packages/embedded/bench/linear/convex",
    "packages/embedded/bench/linear/local",
    "packages/embedded/bench/linear/convex/schema.ts",
  ],
];

const shown = (paths: string[]): string =>
  paths.map((path) => relative(root, path)).join(", ") || "nothing";

/** The package's sources outside `_generated/` and the Convex CLI's version: what codegen reads. */
const inputs = (): string => {
  const hash = createHash("sha256");
  const files = readdirSync(join(pkg, "src"), { recursive: true, encoding: "utf8" })
    .map((path) => join("src", path))
    .filter((path) => !path.includes("_generated/"))
    .toSorted();
  for (const path of [...files, "package.json", "node_modules/convex/package.json"]) {
    const file = join(pkg, path);
    let content: Buffer | string = "";
    try {
      content = readFileSync(file);
    } catch {}
    hash.update(path).update("\0").update(content).update("\0");
  }
  return hash.digest("hex");
};

/** Regenerate the component API unless its inputs match the last run's. */
const api = async (): Promise<void> => {
  const key = inputs();
  const record = join(target, "generate/codegen.key");
  const generated = join(pkg, "src/component/_generated");
  if (existsSync(generated) && existsSync(record) && readFileSync(record, "utf8") === key) {
    process.stdout.write("convex codegen: component unchanged\n");
    return;
  }
  const convex = bin(root, "convex");
  // A backend of its own never contends for a fixed port and never reaches a cloud deployment.
  await using backend = await Backend.open(`codegen-${process.pid}`, convex, pkg);
  execFileSync(convex, ["codegen", "--component-dir", "src/component", "--typecheck", "disable"], {
    cwd: pkg,
    env: { ...process.env, ...backend.env },
    stdio: "inherit",
  });
  mkdirSync(join(target, "generate"), { recursive: true });
  writeFileSync(record, key);
};

/** Write every application's embedded contract through the built bundler; return which moved. */
const applications = (): string[] => {
  const contracts = APPLICATIONS.flatMap(([, convex]) =>
    ["embedded.generated.ts", "embeddedSearch.ts"].map((module) => join(root, convex, module)),
  );
  const read = (path: string): string | undefined =>
    existsSync(path) ? readFileSync(path, "utf8") : undefined;
  const before = contracts.map(read);
  const described = APPLICATIONS.map(([app, convexDir, local, schema]) => ({
    root: join(root, app),
    convexDir: join(root, convexDir),
    local: [join(root, local)],
    schema: join(root, schema),
  }));
  execFileSync("node", [join(import.meta.dirname, "generated.ts"), JSON.stringify(described)], {
    cwd: root,
    stdio: "inherit",
  });
  return contracts.filter((path, at) => read(path) !== before[at]);
};

const derive = async (): Promise<Contract> =>
  new Contract(await Declaration.open(root), surfaces(root, target));

const [mode, ...rest] = process.argv.slice(2);
try {
  if (mode === "--ids") {
    const derived = surfaces(root, target);
    const declarations =
      rest.length === 0
        ? [await Declaration.open(root)]
        : rest.map((path) => {
            const declaration = Declaration.decode(JSON.parse(readFileSync(path, "utf8")));
            if (declaration === undefined) throw new Error(`${path}: not a valid declaration`);
            return declaration;
          });
    const ids = declarations.map((declaration) => new Contract(declaration, derived).ids);
    process.stdout.write(`${JSON.stringify(ids)}\n`);
  } else if (mode === "--check") {
    (await derive()).check(root, target);
    process.stdout.write("contract: every generated output matches its sources\n");
  } else if (mode === undefined) {
    const staged = await stage(root);
    const written = (await derive()).write(root, target);
    const rewritten = [...new Set([...staged, ...written])].toSorted();
    await api();
    execFileSync(vp, ["run", "build:ts"], { cwd: pkg, stdio: "inherit" });
    rewritten.push(...applications());
    // `convex dev` resolves the component through `dist/` and rebundles only when its config
    // changes, so a running one picks the rebuild up from this touch.
    const config = join(root, "demos/app/convex/convex.config.ts");
    utimesSync(config, new Date(), new Date());
    process.stdout.write(`rewrote ${shown(rewritten)}\n`);
  } else {
    throw new Error(`unknown option ${mode}; use --check or --ids`);
  }
} catch (error) {
  process.stderr.write(`generate: ${error instanceof Error ? error.message : String(error)}\n`);
  process.exitCode = 1;
}
