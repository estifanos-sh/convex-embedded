import { execFileSync } from "node:child_process";
import { existsSync, mkdtempSync, readFileSync, readdirSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, relative, sep } from "node:path";
import { fileURLToPath } from "node:url";

import { describe, expect, test } from "vitest";

import { loadWasmModule } from "../../src/browser/artifact";
import { NodeArtifact } from "../../src/node/artifact";
import { CURRENT_STORAGE_BINDING_CONTRACT_ID } from "../../src/storage/contract";

const MISMATCHED_BINDING_CONTRACT_DIGEST = "0".repeat(64);
const COMPONENT_RUNTIME_MODULES = [
  "_generated/component.mjs",
  "convex.config.js",
  "file.js",
  "merge.js",
  "merge/engine.js",
  "merge/field.js",
  "merge/lineage.js",
  "mutation.js",
  "protocol.js",
  "rev.js",
  "schema.js",
];
const COMPONENT_RUNTIME_DIRECTORIES = ["_generated", "merge"];
const AUXILIARY_RUNTIME_MODULES = {
  bun: ["native.d.mts", "native.mjs"],
  devtools: ["index.d.mts", "index.mjs", "testing.d.mts", "testing.mjs"],
  expo: ["index.d.mts", "index.mjs"],
} as const;

function componentRuntimeModules(root: string): string[] {
  const modules: string[] = [];
  const visit = (directory: string): void => {
    for (const entry of readdirSync(directory, { withFileTypes: true })) {
      const path = join(directory, entry.name);
      if (entry.isDirectory()) visit(path);
      else if (entry.isFile() && /\.m?js$/.test(entry.name)) {
        modules.push(relative(root, path).split(sep).join("/"));
      }
    }
  };
  visit(root);
  return modules.sort();
}

function componentRuntimeDirectories(root: string): string[] {
  const directories: string[] = [];
  const visit = (directory: string): void => {
    for (const entry of readdirSync(directory, { withFileTypes: true })) {
      if (!entry.isDirectory()) continue;
      const path = join(directory, entry.name);
      directories.push(relative(root, path).split(sep).join("/"));
      visit(path);
    }
  };
  visit(root);
  return directories.sort();
}

function directoryEntries(root: string): string[] {
  return readdirSync(root).sort();
}

/**
 * Copies the packaged addon and rewrites the binding contract id it answers with.
 *
 * @remarks
 * A real addon rather than a module double, because the verdict under test is the one a production
 * load reaches through `require` of a `.node` path (the rule). The id is a fixed-width hex
 * digest inside the binary, so the copy stays byte-for-byte the same length; macOS invalidates the
 * addon's ad-hoc signature on any edit, so the copy is re-signed before anything can open it.
 */
function writeMismatchedArtifact(source: string, directory: string): string {
  const bytes = readFileSync(source);
  const digest = CURRENT_STORAGE_BINDING_CONTRACT_ID.slice("sha256:".length);
  const at = bytes.indexOf(digest);
  if (at === -1) throw new Error(`no binding contract id to rewrite in ${source}`);
  bytes.write(MISMATCHED_BINDING_CONTRACT_DIGEST, at, "utf8");
  const path = join(directory, "convex-embedded.node");
  writeFileSync(path, bytes);
  if (process.platform === "darwin") {
    execFileSync("codesign", ["-f", "-s", "-", path], { stdio: "ignore" });
  }
  return path;
}

const unsupported = (platform: NodeJS.Platform, arch: NodeJS.Architecture): string | undefined =>
  new NodeArtifact({ platform, arch }).unsupported;

describe("Node native artifact platforms", () => {
  test("requires an explicitly supplied artifact on Intel macOS", () => {
    expect(unsupported("darwin", "x64")).toContain("does not ship a prebuilt");
    expect(unsupported("darwin", "x64")).toContain("CONVEX_EMBEDDED_NATIVE");
  });

  test("keeps package-owned artifacts on supported Node platforms", () => {
    expect(unsupported("darwin", "arm64")).toBeUndefined();
    expect(unsupported("linux", "x64")).toBeUndefined();
    expect(unsupported("linux", "arm64")).toBeUndefined();
    expect(unsupported("win32", "x64")).toBeUndefined();
  });

  test("rejects a browser module without the binding contract", async () => {
    await expect(
      loadWasmModule({
        Store: { open: () => undefined },
        apiVersion: () => 10,
        contractId: () => "sha256:legacy",
      } as never),
    ).rejects.toThrow("did not export bindingContractId");
  });
});

describe("Browser WASM artifact loading", () => {
  test("binds generated memory metadata to the packaged artifact", () => {
    const packageRoot = fileURLToPath(new URL("../..", import.meta.url));
    const wasm = readFileSync(join(packageRoot, "dist/wasm/index.wasm"));
    const metadata = JSON.parse(
      readFileSync(join(packageRoot, "dist/wasm/memory.json"), "utf8"),
    ) as unknown;
    expect(metadata).toEqual({ initialMemoryPages: wasmMemoryImportMinimum(wasm) });

    const browser = readFileSync(join(packageRoot, "dist/browser.mjs"), "utf8");
    const worker = browser.match(
      /new URL\("(\.\/browser-embedded\.mjs)", import\.meta\.url\)/,
    )?.[1];
    expect(worker).toBeTypeOf("string");
    const workerSource = readFileSync(join(packageRoot, "dist", worker as string), "utf8");
    const runtime = workerSource.match(/import\("(\.\/runtime-[^"]+\.mjs)"\)/)?.[1];
    expect(runtime).toBeTypeOf("string");
    expect(readFileSync(join(packageRoot, "dist", runtime as string), "utf8")).toContain(
      "wasm/memory.json",
    );
  });
});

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

describe("Published component artifacts", () => {
  test("contains only the current component module allowlist", () => {
    const packageRoot = fileURLToPath(new URL("../..", import.meta.url));
    const componentRoot = join(packageRoot, "dist", "component");
    const modules = componentRuntimeModules(componentRoot);
    const directories = componentRuntimeDirectories(componentRoot);
    expect(modules).toEqual(COMPONENT_RUNTIME_MODULES);
    expect(directories).toEqual(COMPONENT_RUNTIME_DIRECTORIES);
    for (const directory of directories)
      expect(modules.some((module) => module.startsWith(`${directory}/`))).toBe(true);
  });

  test("contains only the current auxiliary runtime module allowlists", () => {
    const packageRoot = fileURLToPath(new URL("../..", import.meta.url));
    for (const [directory, modules] of Object.entries(AUXILIARY_RUNTIME_MODULES)) {
      expect(directoryEntries(join(packageRoot, "dist", directory))).toEqual(modules);
    }
  });
});

/**
 * macOS validates the code signature of a dynamic library the first time it opens one at a given
 * path — hundreds of milliseconds for an addon this size — and answers from cache afterwards. A
 * loader that stages the addon somewhere per open pays that on every machine whose cache is cold,
 * so the path a load hands to `require` has to be the artifact's own and has to be the same one
 * every time.
 */
describe("Node native artifact loading", () => {
  test("loads the addon in place rather than from a staged copy", () => {
    for (const candidate of new NodeArtifact().candidates) {
      expect(candidate.startsWith(tmpdir())).toBe(false);
    }
  });

  test("resolves one artifact path across opens in a process", () => {
    expect(new NodeArtifact().candidates).toEqual(new NodeArtifact().candidates);
    expect(new NodeArtifact().open()).toBe(new NodeArtifact().open());
  });

  /**
   * An artifact the operator named is not one candidate among several. A load that falls through
   * its contract verdict to a discovered addon opens against something nobody asked for.
   */
  /**
   * Copies, patches and re-signs the packaged addon — 16.7MB through `codesign`
   * — so the default five seconds is not a budget this can rely on when the
   * suite is loaded. It runs in well under a second on a quiet machine.
   */
  test(
    "refuses an explicitly named artifact whose binding contract does not match",
    { timeout: 30_000 },
    () => {
      const packaged = new NodeArtifact().candidates.find((candidate) => existsSync(candidate));
      expect(packaged).toBeTypeOf("string");
      const directory = mkdtempSync(join(tmpdir(), "convex-embedded-mismatch-"));
      const previous = process.env.CONVEX_EMBEDDED_NATIVE;
      try {
        const mismatched = writeMismatchedArtifact(packaged as string, directory);
        process.env.CONVEX_EMBEDDED_NATIVE = mismatched;
        expect(() => new NodeArtifact().open()).toThrow(
          `storage artifact binding contract mismatch at ${mismatched}`,
        );
      } finally {
        if (previous === undefined) delete process.env.CONVEX_EMBEDDED_NATIVE;
        else process.env.CONVEX_EMBEDDED_NATIVE = previous;
        rmSync(directory, { force: true, recursive: true });
      }
    },
  );

  /**
   * The refusal above and this load are one branch. Without this, a loader that threw on every
   * explicitly named artifact would satisfy the refusal completely.
   */
  test("loads an explicitly named artifact whose binding contract matches", () => {
    const packaged = new NodeArtifact().candidates.find((candidate) => existsSync(candidate));
    expect(packaged).toBeTypeOf("string");
    const previous = process.env.CONVEX_EMBEDDED_NATIVE;
    try {
      process.env.CONVEX_EMBEDDED_NATIVE = packaged;
      expect(new NodeArtifact().open().bindingContractId()).toBe(
        CURRENT_STORAGE_BINDING_CONTRACT_ID,
      );
    } finally {
      if (previous === undefined) delete process.env.CONVEX_EMBEDDED_NATIVE;
      else process.env.CONVEX_EMBEDDED_NATIVE = previous;
    }
  });
});
