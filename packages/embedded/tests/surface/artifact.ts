import { execFileSync } from "node:child_process";
import { existsSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { fileURLToPath } from "node:url";

import { describe, expect, test } from "vitest";

import { nativeTarget } from "../config/native.ts";
import { Artifact } from "../../src/storage/artifact";
import { CURRENT_STORAGE_BINDING_CONTRACT_ID } from "../../src/storage/contract";
import { host } from "../testkit/native";
import { Scratch } from "../testkit/scratch";

const MISMATCHED_BINDING_CONTRACT_DIGEST = "0".repeat(64);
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

describe("Browser WASM artifact loading", () => {
  test("binds generated memory metadata to the packaged artifact", () => {
    const packageRoot = fileURLToPath(new URL("../..", import.meta.url));
    const wasm = readFileSync(join(packageRoot, "dist/wasm/index.wasm"));
    const metadata = JSON.parse(
      readFileSync(join(packageRoot, "dist/wasm/memory.json"), "utf8"),
    ) as { initialMemoryPages: unknown; files: unknown };
    expect(metadata.initialMemoryPages).toBe(wasmMemoryImportMinimum(wasm));
    expect(metadata.files).toEqual(["", ...Array.from({ length: 15 }, (_, at) => `-${at + 1}`)]);

    const browser = readFileSync(join(packageRoot, "dist/browser.mjs"), "utf8");
    const worker = browser.match(
      /new URL\("(\.\/browser-embedded\.mjs)", import\.meta\.url\)/,
    )?.[1];
    expect(worker).toBeTypeOf("string");
    const workerSource = readFileSync(join(packageRoot, "dist", worker as string), "utf8");
    // The page compiles the artifact for its worker, and the worker compiles it when handed none,
    // so both resolve the artifact and its sidecar from one chunk beside `wasm/`.
    const programs = [browser, workerSource].map((source) =>
      [...source.matchAll(/from "(\.\/[^"/]+\.mjs)"/g)]
        .map((match) => match[1] as string)
        .filter((chunk) =>
          /class Program\b/.test(readFileSync(join(packageRoot, "dist", chunk), "utf8")),
        ),
    );
    expect(programs[0]).toHaveLength(1);
    expect(programs[1]).toEqual(programs[0]);
    const program = readFileSync(join(packageRoot, "dist", programs[0]?.[0] as string), "utf8");
    expect(program).toContain('new URL("./wasm/memory.json", import.meta.url)');
    expect(program).toContain('new URL("./wasm/index.wasm", import.meta.url)');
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

/**
 * macOS validates the code signature of a dynamic library the first time it opens one at a given
 * path — hundreds of milliseconds for an addon this size — and answers from cache afterwards. A
 * loader that stages the addon somewhere per open pays that on every machine whose cache is cold,
 * so the path a load hands to `require` has to be the artifact's own and has to be the same one
 * every time.
 */
describe("Node native artifact loading", () => {
  test("loads the addon in place, so one process resolves one module across opens", () => {
    expect(packagedArtifact().startsWith(tmpdir())).toBe(false);
    expect(Artifact.open(host()).module).toBe(Artifact.open(host()).module);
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
      const packaged = packagedArtifact();
      const directory = Scratch.directory("convex-embedded-mismatch-");
      try {
        const mismatched = writeMismatchedArtifact(packaged, directory);
        expect(() => Artifact.open(host(mismatched))).toThrow(
          `storage artifact binding contract mismatch at ${mismatched}`,
        );
      } finally {
        rmSync(directory, { force: true, recursive: true });
      }
    },
  );

  /**
   * The refusal above and this load are one branch. Without this, a loader that threw on every
   * explicitly named artifact would satisfy the refusal completely.
   */
  test("loads an explicitly named artifact whose binding contract matches", () => {
    const explicit = Artifact.open(host(packagedArtifact()));
    expect(explicit.module.bindingContractId()).toBe(CURRENT_STORAGE_BINDING_CONTRACT_ID);
  });
});

function packagedArtifact(): string {
  const packaged = fileURLToPath(
    new URL(`../../dist/native/${nativeTarget()}/convex-embedded.node`, import.meta.url),
  );
  if (!existsSync(packaged)) throw new Error("no packaged native artifact to load");
  return packaged;
}
