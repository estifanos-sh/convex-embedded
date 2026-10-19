// The compilers' view of every boundary: rustdoc JSON for its crates, the declarations tsc emits
// (comments removed) that each TypeScript side's roots export or name transitively, the bytes the
// store's record codecs write for its samples, and the digest of the frames the sequence codec
// writes for its fixed histories. A byte-format change made alike in both engines keeps every
// signature and still breaks older deployed peers, so the encoder's output is digested in too; for
// the same reason the bytecode the vendored QuickJS-ng writes for a fixed program is digested into
// the `script` identity, since QuickJS reads bytecode unchecked.
import { execFileSync, type ExecFileSyncOptions } from "node:child_process";
import { createHash } from "node:crypto";
import { existsSync, mkdtempSync, readFileSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";

import { compare } from "./canonical.ts";
import { Rustdoc } from "./rustdoc.ts";

type Crate = [name: string, documentPrivate: boolean, select: Set<string> | undefined];

// The sequence crate's wire vocabulary: the records a device pushes and the entries and answers a
// deployment sends back.
const SEQUENCE_WIRE = new Set([
  "Record",
  "Write",
  "Edit",
  "Change",
  "Entry",
  "Canon",
  "Op",
  "Answer",
  "Step",
  "Id",
  "Writer",
]);
// The remote crate's request and answer shapes, and the bounds it enforces on them.
const REMOTE_WIRE = new Set(["push", "pull", "page", "upload"]);
/**
 * The crates whose API is each boundary; whether private items count (the mobile crate is the
 * bridge itself); and, for a crate only part of whose API crosses, the root items that do.
 */
export const CRATES: Record<string, Crate[]> = {
  wire: [
    ["sequence", false, SEQUENCE_WIRE],
    ["remote", false, REMOTE_WIRE],
  ],
  storage: [
    ["binding", false, undefined],
    ["device", false, undefined],
    ["node", false, undefined],
    ["storage", false, undefined],
    ["value", false, undefined],
  ],
  mobile: [["mobile", true, undefined]],
  browser: [],
  script: [["script", false, undefined]],
};
const DECLARATIONS: Record<string, string[]> = {
  wire: ["src/sequence/op.ts"],
  storage: [
    "src/storage/call.ts",
    "src/storage/native.ts",
    "src/storage/loop.ts",
    "src/storage/artifact.ts",
  ],
  mobile: [
    "specs/NativeConvexEmbedded.ts",
    "src/native/runtime.ts",
    "src/native/handle.ts",
    "src/native/store.ts",
    "src/native/loop.ts",
  ],
  browser: [
    "src/browser/coordinator/protocol.ts",
    "src/worker/protocol.ts",
    "src/worker/identity.ts",
  ],
  script: ["src/device/engine.ts", "src/device/context/port.ts"],
};
// This script's own outputs; a surface that read them would derive an identity from itself.
const GENERATED = /(^|\/)(_generated\/|contract\/generated\.d\.ts$|contract\.d\.ts$)/;
// Dependencies are capped; the workspace's own crates build warning-free or the contract fails.
const RUSTDOC = [
  "-Z",
  "unstable-options",
  "--output-format",
  "json",
  "--cap-lints",
  "allow",
  "-D",
  "warnings",
];
const TSC = [
  "--ignoreConfig",
  "--declaration",
  "--emitDeclarationOnly",
  "--removeComments",
  "--noCheck",
  "--skipLibCheck",
  "--target",
  "esnext",
  "--module",
  "preserve",
  "--moduleResolution",
  "bundler",
  "--allowImportingTsExtensions",
  "--resolveJsonModule",
  "--types",
  "node",
  "--lib",
  "es2024,esnext.disposable",
];

export interface Surfaces {
  rust: Record<string, unknown>;
  typescript: Record<string, Record<string, string>>;
  records: string;
  frames: string;
  bytecode: string;
}

export const bin = (root: string, name: string): string =>
  [
    join(root, "packages/embedded/node_modules/.bin", name),
    join(root, "node_modules/.bin", name),
  ].find(existsSync) ?? name;

const read = (command: string, args: string[], options: ExecFileSyncOptions): string =>
  execFileSync(command, args, {
    ...options,
    encoding: "utf8",
    maxBuffer: 1 << 30,
    stdio: ["ignore", "pipe", "inherit"],
  }).toString();

export const surfaces = (root: string, target: string): Surfaces => {
  // Its own target directory, so rustdoc never waits on cargo's lock behind another build.
  const cargo = { cwd: root, env: { ...process.env, CARGO_TARGET_DIR: join(target, "contract") } };
  const records = read(
    "cargo",
    ["run", "-q", "--locked", "-p", "storage", "--example", "records"],
    cargo,
  );
  const frames = createHash("sha256")
    .update(
      read("cargo", ["run", "-q", "--locked", "-p", "sequence", "--example", "frames"], cargo),
    )
    .digest("hex");
  const bytecode = createHash("sha256")
    .update(
      read(
        "cargo",
        ["run", "-q", "--locked", "-p", "script", "--features", "compile", "--example", "bytecode"],
        cargo,
      ),
    )
    .digest("hex");
  return { rust: crates(cargo), typescript: declarations(root), records, frames, bytecode };
};

const crates = (cargo: ExecFileSyncOptions): Record<string, unknown> => {
  const metadata = JSON.parse(
    read("cargo", ["metadata", "--format-version", "1", "--no-deps"], cargo),
  );
  const libraries = new Map<string, string>();
  for (const pkg of metadata.packages) {
    for (const t of pkg.targets) {
      if (t.kind.some((kind: string) => ["lib", "rlib", "cdylib"].includes(kind))) {
        libraries.set(pkg.name, t.name.replaceAll("-", "_"));
      }
    }
  }
  const unique = new Map(
    Object.values(CRATES)
      .flat()
      .map((crate) => [crate[0], crate]),
  );
  const rust: Record<string, unknown> = {};
  for (const [crate, documentPrivate, select] of [...unique.values()].toSorted((a, b) =>
    compare(a[0], b[0]),
  )) {
    const flags = documentPrivate ? ["--document-private-items"] : [];
    const features = crate === "mobile" ? ["--features", "abi"] : [];
    execFileSync(
      "cargo",
      [
        "rustdoc",
        "-p",
        crate,
        "--lib",
        "--locked",
        "--quiet",
        ...features,
        "--",
        ...RUSTDOC,
        ...flags,
      ],
      { ...cargo, stdio: "inherit" },
    );
    const path = join(metadata.target_directory, "doc", `${libraries.get(crate)}.json`);
    rust[crate] = new Rustdoc(JSON.parse(readFileSync(path, "utf8")), documentPrivate).read(select);
  }
  return rust;
};

const declarations = (root: string): Record<string, Record<string, string>> => {
  const pkg = join(root, "packages/embedded");
  const typescript: Record<string, Record<string, string>> = {};
  for (const [name, roots] of Object.entries(DECLARATIONS)) {
    if (roots.length === 0) {
      typescript[name] = {};
      continue;
    }
    const out = mkdtempSync(join(tmpdir(), "embedded-contract-"));
    try {
      execFileSync(bin(root, "tsc"), [...TSC, "--rootDir", ".", "--outDir", out, ...roots], {
        cwd: pkg,
        stdio: "inherit",
      });
      const reached: Record<string, string> = JSON.parse(
        read("node", [join(import.meta.dirname, "reach.ts"), out, ...roots], { cwd: root }),
      );
      typescript[name] = Object.fromEntries(
        Object.entries(reached)
          .filter(([path]) => !GENERATED.test(path))
          .toSorted(([a], [b]) => compare(a, b)),
      );
    } finally {
      rmSync(out, { recursive: true, force: true });
    }
  }
  return typescript;
};
