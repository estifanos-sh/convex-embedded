import { execFileSync } from "node:child_process";
import { existsSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";

import { describe, expect, test } from "vitest";

import { loadWasmModule } from "../../src/browser/artifact";
import {
  loadNativeModule,
  nativeArtifactCandidates,
  nativePlatformUnsupported,
} from "../../src/node/artifact";
import { CURRENT_STORAGE_BINDING_CONTRACT_ID } from "../../src/storage/contract";

const MISMATCHED_BINDING_CONTRACT_DIGEST = "0".repeat(64);

/**
 * Copies the packaged addon and rewrites the binding contract id it answers with.
 *
 * @remarks
 * A real addon rather than a module double, because the verdict under test is the one a production
 * load reaches through `require` of a `.node` path (`law:fake-parity`). The id is a fixed-width hex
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

describe("Node native artifact platforms", () => {
  test("requires an explicitly supplied artifact on Intel macOS", () => {
    expect(nativePlatformUnsupported("darwin", "x64")).toContain("does not ship a prebuilt");
    expect(nativePlatformUnsupported("darwin", "x64")).toContain("CONVEX_EMBEDDED_NATIVE");
  });

  test("keeps package-owned artifacts on supported Node platforms", () => {
    expect(nativePlatformUnsupported("darwin", "arm64")).toBeUndefined();
    expect(nativePlatformUnsupported("linux", "x64")).toBeUndefined();
    expect(nativePlatformUnsupported("linux", "arm64")).toBeUndefined();
    expect(nativePlatformUnsupported("win32", "x64")).toBeUndefined();
  });

  test("rejects an explicit legacy browser module instead of silently loading another artifact", async () => {
    await expect(
      loadWasmModule({
        Store: { open: () => undefined },
        apiVersion: () => 10,
        contractId: () => "sha256:legacy",
      } as never),
    ).rejects.toThrow("did not export bindingContractId");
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
    for (const candidate of nativeArtifactCandidates()) {
      expect(candidate.startsWith(tmpdir())).toBe(false);
    }
  });

  test("resolves one artifact path across opens in a process", () => {
    expect(nativeArtifactCandidates()).toEqual(nativeArtifactCandidates());
    expect(loadNativeModule()).toBe(loadNativeModule());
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
      const packaged = nativeArtifactCandidates().find((candidate) => existsSync(candidate));
      expect(packaged).toBeTypeOf("string");
      const directory = mkdtempSync(join(tmpdir(), "convex-embedded-mismatch-"));
      const previous = process.env.CONVEX_EMBEDDED_NATIVE;
      try {
        const mismatched = writeMismatchedArtifact(packaged as string, directory);
        process.env.CONVEX_EMBEDDED_NATIVE = mismatched;
        expect(() => loadNativeModule()).toThrow(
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
    const packaged = nativeArtifactCandidates().find((candidate) => existsSync(candidate));
    expect(packaged).toBeTypeOf("string");
    const previous = process.env.CONVEX_EMBEDDED_NATIVE;
    try {
      process.env.CONVEX_EMBEDDED_NATIVE = packaged;
      expect(loadNativeModule().bindingContractId()).toBe(CURRENT_STORAGE_BINDING_CONTRACT_ID);
    } finally {
      if (previous === undefined) delete process.env.CONVEX_EMBEDDED_NATIVE;
      else process.env.CONVEX_EMBEDDED_NATIVE = previous;
    }
  });
});
