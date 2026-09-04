import { execFileSync } from "node:child_process";
import { cpSync, existsSync } from "node:fs";
import { dirname, resolve } from "node:path";

import { cargoTargetDir, skipWasmOpt } from "../../../config/build.ts";

const repo = resolve(import.meta.dirname, "../../..");
const target = cargoTargetDir();
const output = resolve(target, "wasm32-unknown-unknown/release-compactor/loro_compactor.wasm");
const artifacts = ["scalar", "verify", "loro"] as const;
const destination = (artifact: (typeof artifacts)[number]) =>
  resolve(import.meta.dirname, `../src/component/crdt/${artifact}.wasm`);
const cargo = execFileSync("rustup", ["which", "cargo"], { cwd: repo, encoding: "utf8" }).trim();
const rustc = execFileSync("rustup", ["which", "rustc"], { cwd: repo, encoding: "utf8" }).trim();
const toolchainLib = resolve(dirname(rustc), "../lib");
const dyldLibraryPath = [toolchainLib, process.env.DYLD_LIBRARY_PATH].filter(Boolean).join(":");
const binName = (name: string) => (process.platform === "win32" ? `${name}.cmd` : name);

function resolveTool(name: string): string | undefined {
  const packageTool = resolve(import.meta.dirname, "../node_modules/.bin", binName(name));
  if (existsSync(packageTool)) return packageTool;
  const workspaceTool = resolve(repo, "node_modules/.bin", binName(name));
  if (existsSync(workspaceTool)) return workspaceTool;
  const probe = process.platform === "win32" ? "where" : "which";
  try {
    return execFileSync(probe, [name], { encoding: "utf8" }).split(/\r?\n/)[0]?.trim();
  } catch {
    return undefined;
  }
}

for (const artifact of artifacts) {
  execFileSync(
    cargo,
    [
      "build",
      "--locked",
      "-Z",
      "build-std=std",
      "-Z",
      "build-std-features=optimize_for_size",
      "--profile",
      "release-compactor",
      "--target",
      "wasm32-unknown-unknown",
      "-p",
      "loro-compactor",
      "--no-default-features",
      "--features",
      artifact,
    ],
    {
      cwd: repo,
      env: {
        ...process.env,
        CARGO_TARGET_DIR: target,
        RUSTC: rustc,
        ...(process.platform === "darwin" ? { DYLD_LIBRARY_PATH: dyldLibraryPath } : {}),
      },
      stdio: "inherit",
    },
  );
  cpSync(output, destination(artifact));
}

const wasmOpt = resolveTool("wasm-opt");
if (skipWasmOpt()) {
  console.log("Skipping wasm-opt -Oz step: CONVEX_EMBEDDED_SKIP_WASM_OPT=1.");
} else if (wasmOpt) {
  for (const artifact of artifacts)
    execFileSync(
      wasmOpt,
      [
        "-Oz",
        "--converge",
        "--strip-debug",
        "--strip-dwarf",
        "--strip-producers",
        "--enable-bulk-memory",
        "--enable-bulk-memory-opt",
        "--enable-nontrapping-float-to-int",
        destination(artifact),
        "-o",
        destination(artifact),
      ],
      { cwd: repo, stdio: "inherit" },
    );
} else {
  throw new Error(
    "Missing wasm-opt. Run `vp install` to install binaryen, or set " +
      "CONVEX_EMBEDDED_SKIP_WASM_OPT=1 for an explicitly unoptimized build.",
  );
}

const { readFileSync, readdirSync } = await import("node:fs");
const common = [
  "memory",
  "input_alloc",
  "input_free",
  "output_pointer",
  "output_len",
  "error_pointer",
  "error_len",
];
const expected: Record<
  (typeof artifacts)[number],
  {
    readonly exports: readonly string[];
    readonly imports: readonly {
      readonly module: string;
      readonly name: string;
      readonly kind: string;
    }[];
  }
> = {
  scalar: {
    exports: [
      ...common,
      "__getrandom_custom",
      "verify_reset",
      "verify_base_import",
      "intent_verify",
      "materialize_json",
      "snapshot_export",
    ],
    imports: [{ module: "env", name: "random_get", kind: "function" }],
  },
  verify: {
    exports: [...common, "verify_reset", "verify_base_import", "intent_verify", "snapshot_export"],
    imports: [],
  },
  loro: {
    exports: [
      ...common,
      "__getrandom_custom",
      "verify_reset",
      "verify_base_import",
      "materialize_json",
    ],
    imports: [{ module: "env", name: "random_get", kind: "function" }],
  },
};
const sourceArtifacts = readdirSync(resolve(import.meta.dirname, "../src/component/crdt"))
  .filter((entry) => entry.endsWith(".wasm"))
  .sort();
if (
  sourceArtifacts.join("\\n") !==
  artifacts
    .slice()
    .sort()
    .map((artifact) => `${artifact}.wasm`)
    .join("\\n")
) {
  throw new Error(`CRDT Wasm artifact audit failed: ${sourceArtifacts.join(", ")}`);
}
for (const artifact of artifacts) {
  const module = new WebAssembly.Module(readFileSync(destination(artifact)));
  const actual = WebAssembly.Module.exports(module)
    .map(({ name }) => name)
    .sort();
  const wanted = expected[artifact].exports.slice().sort();
  if (actual.join("\\n") !== wanted.join("\\n")) {
    throw new Error(`${artifact}.wasm export audit failed: ${actual.join(", ")}`);
  }
  const imports = WebAssembly.Module.imports(module)
    .map(({ module: moduleName, name, kind }) => ({ module: moduleName, name, kind }))
    .sort((left, right) =>
      `${left.module}:${left.name}`.localeCompare(`${right.module}:${right.name}`),
    );
  const wantedImports = expected[artifact].imports
    .slice()
    .sort((left, right) =>
      `${left.module}:${left.name}`.localeCompare(`${right.module}:${right.name}`),
    );
  if (JSON.stringify(imports) !== JSON.stringify(wantedImports)) {
    throw new Error(`${artifact}.wasm import audit failed: ${JSON.stringify(imports)}`);
  }
}
const verifyModule = new WebAssembly.Module(readFileSync(destination("verify")));
const verify = new WebAssembly.Instance(verifyModule).exports as {
  snapshot_export(maxLen: number): number;
  output_len(): number;
  error_len(): number;
};
if (verify.snapshot_export(0) !== -1 || verify.output_len() !== 0 || verify.error_len() === 0) {
  throw new Error("Loro compactor WASM ABI smoke test did not reject an oversized export.");
}
if (verify.snapshot_export(1_024) !== 0 || verify.output_len() === 0) {
  throw new Error("Loro compactor WASM ABI smoke test failed to export an empty checkpoint.");
}
