// Regenerates everything derived from the package's source: the name of Convex's ICU data file
// (`tools/icu.ts`), the contract identities and every output they write, the component API (Convex codegen against a private backend), `dist`, each
// application's checked-in `_embedded/` (contract, builders and transports), and the root
// application's API (Convex codegen again), and the Lean of the spec's machines (`tools/spec/emit.ts`).
//
//   node tools/generate.ts                 regenerate; print what was rewritten
//   node tools/generate.ts --check         fail if any contract output, an application's
//                                          `_embedded/` or a Convex `_generated/` drifted from its
//                                          sources
//   node tools/generate.ts --ids [a.json…] print the identities, of the source or of declarations
import { execFileSync } from "node:child_process";
import { createHash } from "node:crypto";
import {
  existsSync,
  mkdirSync,
  readFileSync,
  readdirSync,
  rmSync,
  statSync,
  utimesSync,
  writeFileSync,
} from "node:fs";
import { join, relative, resolve } from "node:path";

import { runnerImport } from "vite-plus";

import { Backend } from "./backend.ts";
import { Contract, Header, stage } from "./contract/contract.ts";
import { Declaration } from "./contract/declaration.ts";
import { Dataset, FILE } from "./icu.ts";
import { Emit } from "./spec/emit.ts";
import { Sentences } from "./sentences.ts";
import { bin, surfaces } from "./contract/surfaces.ts";

const root = resolve(import.meta.dirname, "..");
const pkg = join(root, "packages/embedded");
const target = resolve(root, process.env.CARGO_TARGET_DIR ?? "target");
const vp = process.env.CONVEX_EMBEDDED_VP ?? bin(root, "vp");

// The root application's functions, which the root `convex.json` names.
const APP_FUNCTIONS = "demos/notes/convex";

// Each application with a checked-in `_embedded/`, laid out as its build's plugin lays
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

const read = (path: string): string | undefined =>
  existsSync(path) && statSync(path).isFile() ? readFileSync(path, "utf8") : undefined;

/** Every path under `dir`, none when it does not stand. */
const within = (dir: string): string[] =>
  existsSync(dir)
    ? readdirSync(dir, { recursive: true, encoding: "utf8" }).map((file) => join(dir, file))
    : [];

/**
 * Run `act`, which writes under `dirs`; answer the files it moved. With `check`, each file that
 * moved is put back as it stood.
 */
const moving = async (
  dirs: string[],
  check: boolean,
  act: () => Promise<void>,
): Promise<string[]> => {
  const before = new Map(dirs.flatMap(within).map((path) => [path, read(path)]));
  await act();
  const moved = [...new Set([...before.keys(), ...dirs.flatMap(within)])].filter(
    (path) => read(path) !== before.get(path),
  );
  if (check)
    for (const path of moved) {
      const stood = before.get(path);
      if (stood === undefined) rmSync(path, { force: true });
      else writeFileSync(path, stood);
    }
  return moved;
};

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
 * reads, match the last run's and its `_generated` directory stands. With `check` it always runs,
 * and answers the files of `generated` it moved, each put back as it stood.
 */
const codegen = async (
  name: string,
  cwd: string,
  args: string[],
  generated: string,
  inputs: string[],
  check: boolean,
): Promise<string[]> => {
  const key = digest([...inputs, "packages/embedded/node_modules/convex/package.json"]);
  const record = join(target, `generate/${name}.key`);
  if (
    !check &&
    existsSync(generated) &&
    existsSync(record) &&
    readFileSync(record, "utf8") === key
  ) {
    process.stdout.write(`convex codegen: ${name} unchanged\n`);
    return [];
  }
  const convex = bin(root, "convex");
  return moving([generated], check, async () => {
    // A backend of its own never contends for a fixed port and never reaches a cloud deployment.
    await using backend = await Backend.open(`codegen-${process.pid}`, convex, pkg);
    execFileSync(convex, ["codegen", ...args, "--typecheck", "disable"], {
      cwd,
      env: { ...process.env, ...backend.env },
      stdio: "inherit",
    });
    if (!check) {
      mkdirSync(join(target, "generate"), { recursive: true });
      writeFileSync(record, key);
    }
  });
};

const component = (check: boolean): Promise<string[]> =>
  codegen(
    "component",
    pkg,
    ["--component-dir", "src/component"],
    join(pkg, "src/component/_generated"),
    ["packages/embedded/src", "packages/embedded/package.json"],
    check,
  );

// It reads the component through `dist` and names the modules `applications` writes, so it runs
// after both.
const application = (check: boolean): Promise<string[]> =>
  codegen(
    "application",
    root,
    [],
    join(root, APP_FUNCTIONS, "_generated"),
    [APP_FUNCTIONS, "convex.json"],
    check,
  );

/**
 * Write every application's embedded contract through the built bundler, as the application's own
 * build writes it; return which moved. The bundler is imported from `dist` only now, after
 * `build:ts` rebuilt it. With `check`, each file that moved is put back as it stood.
 */
const applications = async (check: boolean): Promise<string[]> =>
  moving(
    APPLICATIONS.map(([, convex]) => join(root, convex, "_embedded")),
    check,
    async () => {
      const { Bundle, Project } = await import("@estifanos-sh/convex-embedded/bundler");
      for (const [app, convexDir, local, schema] of APPLICATIONS) {
        const { module } = await runnerImport<{
          default: { analysis: InstanceType<typeof Project>["analysis"] };
        }>(join(root, schema), { configFile: false, logLevel: "silent", root: join(root, app) });
        const project = new Project({
          analysis: module.default.analysis,
          convexDir: join(root, convexDir),
          local: [join(root, local)],
          root: join(root, app),
        });
        const bundle = await Bundle.open(project);
        // The device bundle a compile builds imports each module's generated builders.
        await bundle.generated.write();
        if (process.env.CONVEX_EMBEDDED_PACKER) {
          await bundle.compile();
        }
      }
    },
  );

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
    new Sentences(root).write(true);
    const drifted = new Emit(root).check();
    if (drifted.length > 0)
      throw new Error(`${drifted.join(", ")} drifted from the spec's machines`);
    Header.open(root, target).check();
    (await derive()).check(root, target);
    const stale = await component(true);
    execFileSync(vp, ["run", "build:ts"], { cwd: pkg, stdio: "inherit" });
    stale.push(...(await applications(true)), ...(await application(true)));
    if (stale.length > 0) throw new Error(`${shown(stale)} drifted from their sources`);
    process.stdout.write("contract: every generated output matches its sources\n");
  } else if (mode === undefined) {
    const indexed = [
      ...icu(false),
      ...new Sentences(root).write(false),
      ...new Emit(root).write().map((path) => join(root, path)),
    ];
    const staged = await stage(root);
    const header = Header.open(root, target).write();
    const written = (await derive()).write(root, target);
    const rewritten = [...new Set([...indexed, ...header, ...staged, ...written])].toSorted();
    rewritten.push(...(await component(false)));
    execFileSync(vp, ["run", "build:ts"], { cwd: pkg, stdio: "inherit" });
    rewritten.push(...(await applications(false)));
    rewritten.push(...(await application(false)));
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
