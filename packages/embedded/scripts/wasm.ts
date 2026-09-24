import { existsSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { execFileSync } from "node:child_process";
import { dirname, resolve } from "node:path";
import { fileURLToPath } from "node:url";

import { cargoTargetDir, skipWasmOpt } from "../../../config/native.ts";

const packageDir = resolve(dirname(fileURLToPath(import.meta.url)), "..");
const repoRoot = resolve(packageDir, "../..");
// `--testkit` builds the memory gates' artifact: the shipped one plus the counting allocator and
// its `Heap.read` export. It is never packed.
const testkit = process.argv.includes("--testkit");
const outputDir = resolve(packageDir, testkit ? "dist/wasm-testkit" : "dist/wasm");
const artifact = resolve(outputDir, "index.wasm");
const memoryMetadata = resolve(outputDir, "memory.json");
const debugArtifact = resolve(outputDir, "index.debug.wasm");
const generatedTypes = resolve(outputDir, "index.d.ts");
const manifest = resolve(repoRoot, "crates/node/Cargo.toml");
const targetDir = cargoTargetDir();
const binName = (name: string) => (process.platform === "win32" ? `${name}.cmd` : name);
const rustc = execFileSync("rustup", ["which", "rustc"], {
  cwd: repoRoot,
  encoding: "utf8",
}).trim();

function resolveTool(name: string): string | undefined {
  const local = resolve(packageDir, "node_modules/.bin", binName(name));
  if (existsSync(local)) return local;

  const workspace = resolve(repoRoot, "node_modules/.bin", binName(name));
  if (existsSync(workspace)) return workspace;

  const probe = process.platform === "win32" ? "where" : "which";
  try {
    return execFileSync(probe, [name], { encoding: "utf8" }).split(/\r?\n/)[0]?.trim();
  } catch {
    return undefined;
  }
}

const napi = resolveTool("napi");
if (!napi) {
  throw new Error(`Missing @napi-rs/cli binary. Run \`vp install\` before building WASM.`);
}

execFileSync(
  napi,
  [
    "build",
    "--profile",
    "release-wasm",
    "--target",
    "wasm32-wasip1-threads",
    "--no-js",
    "--manifest-path",
    manifest,
    "--output-dir",
    outputDir,
    ...(testkit ? ["--features", "testkit"] : []),
  ],
  {
    cwd: repoRoot,
    env: {
      ...process.env,
      CARGO_TARGET_DIR: targetDir,
      RUSTC: rustc,
      // Rebuild std with size-optimized codegen (collapses ~50 monomorphized core::slice::sort
      // instantiations). panic_abort must be listed or the build fails with a duplicate lang
      // item; this keeps unwind-style panic messages, not immediate-abort.
      CARGO_UNSTABLE_BUILD_STD: "std,panic_abort",
      CARGO_UNSTABLE_BUILD_STD_FEATURES: "optimize_for_size",
    },
    stdio: "inherit",
  },
);

if (!existsSync(artifact)) {
  throw new Error(`WASM artifact build did not produce ${artifact}`);
}

const wasmOpt = resolveTool("wasm-opt");
if (skipWasmOpt()) {
  console.log("Skipping wasm-opt -Oz step: CONVEX_EMBEDDED_SKIP_WASM_OPT=1.");
} else if (wasmOpt) {
  execFileSync(
    wasmOpt,
    [
      "-Oz",
      "--strip-debug",
      "--strip-dwarf",
      "--strip-producers",
      "--enable-threads",
      "--enable-bulk-memory",
      "--enable-bulk-memory-opt",
      "--enable-nontrapping-float-to-int",
      artifact,
      "-o",
      artifact,
    ],
    {
      cwd: repoRoot,
      stdio: "inherit",
    },
  );
  console.log(`Optimized WASM artifact with wasm-opt -Oz: ${artifact}`);
} else {
  throw new Error(
    "Missing wasm-opt. Run `vp install` to install binaryen, or set " +
      "CONVEX_EMBEDDED_SKIP_WASM_OPT=1 for an explicitly unoptimized build.",
  );
}

rmSync(debugArtifact, { force: true });
rmSync(generatedTypes, { force: true });
writeFileSync(
  memoryMetadata,
  `${JSON.stringify({ initialMemoryPages: wasmMemoryImportMinimum(readFileSync(artifact)) })}\n`,
);

console.log(`Built WASM artifact: ${artifact}`);

function wasmMemoryImportMinimum(bytes: Uint8Array): number {
  let offset = 8;
  const read = (): number => {
    let value = 0;
    let shift = 0;
    while (true) {
      const byte = bytes[offset];
      if (byte === undefined || shift > 28) throw new Error("invalid WASM unsigned LEB");
      offset += 1;
      value += (byte & 0x7f) * 2 ** shift;
      if ((byte & 0x80) === 0) return value;
      shift += 7;
    }
  };
  const skipName = () => {
    const length = read();
    offset += length;
  };
  while (offset < bytes.length) {
    const section = bytes[offset++];
    const sectionLength = read();
    const end = offset + sectionLength;
    if (section !== 2) {
      offset = end;
      continue;
    }
    for (let count = read(); count > 0; count -= 1) {
      skipName();
      skipName();
      const kind = bytes[offset++];
      if (kind === 0) read();
      else if (kind === 1) {
        offset += 1;
        const flags = read();
        read();
        if (flags & 1) read();
      } else if (kind === 2) {
        const flags = read();
        const minimum = read();
        if (flags & 1) read();
        return minimum;
      } else if (kind === 3) offset += 2;
      else throw new Error("unknown WASM import kind");
    }
    break;
  }
  throw new Error("WASM artifact does not import memory");
}
