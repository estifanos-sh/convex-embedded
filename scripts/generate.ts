// Regenerates everything derived from the package's source: the name of Convex's ICU data file
// (`scripts/icu.ts`), the contract identities and every output they write, the component API (Convex codegen against a private backend), `dist`, each
// application's checked-in `embedded.generated.ts`, `embeddedSearch.ts` and `embeddedTransport/`, and the root
// application's API (Convex codegen again).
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
  statSync,
  utimesSync,
  writeFileSync,
} from "node:fs";
import { join, relative, resolve } from "node:path";

import { Backend } from "./backend.ts";
import { Contract, stage } from "./contract/contract.ts";
import { Declaration } from "./contract/declaration.ts";
import { Header } from "./contract/header.ts";
import { Dataset, FILE } from "./icu.ts";
import { bin, surfaces } from "./contract/surfaces.ts";

const root = resolve(import.meta.dirname, "..");
const pkg = join(root, "packages/embedded");
const target = resolve(root, process.env.CARGO_TARGET_DIR ?? "target");
const vp = process.env.CONVEX_EMBEDDED_VP ?? bin(root, "vp");

// The root application's functions, which the root `convex.json` names.
const APP_FUNCTIONS = "demos/notes/convex";

// Each application with a checked-in `embedded.generated.ts`, laid out as its build's plugin lays
// it out: its root, Convex directory, device-only directory and schema module.
const APPLICATIONS = [
  ["demos/notes/web", "demos/notes/convex", "demos/notes/local", "demos/notes/convex/schema.ts"],
  [
    "packages/embedded",
    "packages/embedded/bench/linear/convex",
    "packages/embedded/bench/linear/local",
    "packages/embedded/bench/linear/convex/schema.ts",
  ],
];

const shown = (paths: string[]): string =>
  paths.map((path) => relative(root, path)).join(", ") || "nothing";

/** A digest of `paths` under the root, each directory's files outside `_generated/` included. */
const digest = (paths: string[]): string => {
  const hash = createHash("sha256");
  const files = paths.flatMap((path) =>
    statSync(join(root, path), { throwIfNoEntry: false })?.isDirectory()
      ? readdirSync(join(root, path), { recursive: true, encoding: "utf8" })
          .map((file) => join(path, file))
          .filter((file) => !file.includes("_generated/"))
          .toSorted()
      : [path],
  );
  for (const path of files) {
    let content: Buffer | string = "";
    try {
      content = readFileSync(join(root, path));
    } catch {}
    hash.update(path).update("\0").update(content).update("\0");
  }
  return hash.digest("hex");
};

/**
 * Run `convex codegen` with `args` in `cwd` against a private backend, unless `inputs`, what it
 * reads, match the last run's and its `_generated` directory stands.
 */
const codegen = async (
  name: string,
  cwd: string,
  args: string[],
  generated: string,
  inputs: string[],
): Promise<void> => {
  const key = digest([...inputs, "packages/embedded/node_modules/convex/package.json"]);
  const record = join(target, `generate/${name}.key`);
  if (existsSync(generated) && existsSync(record) && readFileSync(record, "utf8") === key) {
    process.stdout.write(`convex codegen: ${name} unchanged\n`);
    return;
  }
  const convex = bin(root, "convex");
  // A backend of its own never contends for a fixed port and never reaches a cloud deployment.
  await using backend = await Backend.open(`codegen-${process.pid}`, convex, pkg);
  execFileSync(convex, ["codegen", ...args, "--typecheck", "disable"], {
    cwd,
    env: { ...process.env, ...backend.env },
    stdio: "inherit",
  });
  mkdirSync(join(target, "generate"), { recursive: true });
  writeFileSync(record, key);
};

const component = (): Promise<void> =>
  codegen(
    "component",
    pkg,
    ["--component-dir", "src/component"],
    join(pkg, "src/component/_generated"),
    ["packages/embedded/src", "packages/embedded/package.json"],
  );

// It reads the component through `dist` and names the modules `applications` writes, so it runs
// after both.
const application = (): Promise<void> =>
  codegen("application", root, [], join(root, APP_FUNCTIONS, "_generated"), [
    APP_FUNCTIONS,
    "convex.json",
  ]);

/** Write every application's embedded contract through the built bundler; return which moved. */
const applications = (): string[] => {
  const listed = (): string[] =>
    APPLICATIONS.flatMap(([, convex]) => {
      const transports = join(root, convex, "embeddedTransport");
      return [
        ...["embedded.generated.ts", "embeddedSearch.ts"].map((module) =>
          join(root, convex, module),
        ),
        ...(existsSync(transports)
          ? readdirSync(transports, { recursive: true, encoding: "utf8" }).map((file) =>
              join(transports, file),
            )
          : []),
      ];
    });
  const read = (path: string): string | undefined =>
    existsSync(path) && statSync(path).isFile() ? readFileSync(path, "utf8") : undefined;
  const before = new Map(listed().map((path) => [path, read(path)]));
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
  return [...new Set([...before.keys(), ...listed()])].filter(
    (path) => read(path) !== before.get(path),
  );
};

/** Write the ICU data file's name when it drifted from the pinned data, or with `check`, fail; answer the paths written. */
const icu = (check: boolean): string[] => {
  const text = Dataset.open(root).module;
  const path = join(root, FILE);
  if (existsSync(path) && readFileSync(path, "utf8") === text) return [];
  if (check) throw new Error(`${FILE} drifted from the pinned icudtl.dat`);
  writeFileSync(path, text);
  return [path];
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
    icu(true);
    Header.open(root, target).check();
    (await derive()).check(root, target);
    process.stdout.write("contract: every generated output matches its sources\n");
  } else if (mode === undefined) {
    const indexed = icu(false);
    const staged = await stage(root);
    const header = Header.open(root, target).write();
    const written = (await derive()).write(root, target);
    const rewritten = [...new Set([...indexed, ...header, ...staged, ...written])].toSorted();
    await component();
    execFileSync(vp, ["run", "build:ts"], { cwd: pkg, stdio: "inherit" });
    rewritten.push(...applications());
    await application();
    // `convex dev` resolves the component through `dist/` and rebundles only when its config
    // changes, so a running one picks the rebuild up from this touch.
    const config = join(root, "demos/notes/convex/convex.config.ts");
    utimesSync(config, new Date(), new Date());
    process.stdout.write(`rewrote ${shown(rewritten)}\n`);
  } else {
    throw new Error(`unknown option ${mode}; use --check or --ids`);
  }
} catch (error) {
  process.stderr.write(`generate: ${error instanceof Error ? error.message : String(error)}\n`);
  process.exitCode = 1;
}
