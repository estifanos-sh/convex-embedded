import { copyFileSync, existsSync, mkdirSync, unlinkSync } from "node:fs";
import { randomUUID } from "node:crypto";
import { execFileSync } from "node:child_process";
import { tmpdir } from "node:os";
import { dirname, resolve } from "node:path";
import { fileURLToPath } from "node:url";

import { cargoTargetDir, nativeTarget } from "../../../config/native.ts";
import { CURRENT_WIRE_CONTRACT_ID } from "../src/contract/generated.ts";
import { CURRENT_STORAGE_BINDING_CONTRACT_ID } from "../src/storage/contract.ts";

const packageDir = resolve(dirname(fileURLToPath(import.meta.url)), "..");
const repoRoot = resolve(packageDir, "../..");
const target = nativeTarget();
const targetDir = cargoTargetDir();
const destinationDir = resolve(packageDir, "dist/native", target);
const destination = resolve(destinationDir, "convex-embedded.node");

// Test lanes build with `CONVEX_EMBEDDED_NATIVE_FEATURES=testkit` for the equivalence harness's
// hooks; a shipped artifact is built without it. The contract leaves testkit sources out, so both
// builds speak the same binding.
const features = process.env.CONVEX_EMBEDDED_NATIVE_FEATURES;
execFileSync(
  "cargo",
  ["build", "-p", "node", "--release", "--locked", ...(features ? ["--features", features] : [])],
  {
    cwd: repoRoot,
    env: { ...process.env, CARGO_TARGET_DIR: targetDir },
    stdio: "inherit",
  },
);
const source = resolve(
  targetDir,
  process.platform === "darwin"
    ? "release/libnode.dylib"
    : process.platform === "win32"
      ? "release/node.dll"
      : "release/libnode.so",
);
if (!existsSync(source)) {
  throw new Error(`Native build completed without a release artifact at ${source}.`);
}
mkdirSync(destinationDir, { recursive: true });
copyFileSync(source, destination);
loadNativeArtifact(destination);
console.log(`Copied native artifact: ${destination}`);

function loadNativeArtifact(path: string): void {
  const probe = resolve(
    tmpdir(),
    `convex-embedded-native-probe-${process.pid}-${randomUUID()}.node`,
  );
  copyFileSync(path, probe);
  try {
    // Windows keeps an addon locked for the lifetime of the process that loaded it. Probe in a
    // child so the handle is closed before this process removes the temporary copy.
    execFileSync(
      process.execPath,
      [
        "-e",
        `
          const module = require(process.argv[1]);
          const binding = process.argv[2];
          const contract = process.argv[3];
          const source = process.argv[4];
          if (module.bindingContractId?.() !== binding) {
            throw new Error(\`Native artifact binding contract mismatch after copy: \${source}\`);
          }
          if (module.contractId?.() !== contract) {
            throw new Error(\`Native artifact wire contract mismatch after copy: \${source}\`);
          }
        `,
        probe,
        String(CURRENT_STORAGE_BINDING_CONTRACT_ID),
        String(CURRENT_WIRE_CONTRACT_ID),
        path,
      ],
      { stdio: "inherit" },
    );
  } finally {
    unlinkSync(probe);
  }
}
