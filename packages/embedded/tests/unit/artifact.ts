import { tmpdir } from "node:os";

import { describe, expect, test } from "vitest";

import { loadWasmModule } from "../../src/browser/artifact";
import {
  loadNativeModule,
  nativeArtifactCandidates,
  nativePlatformUnsupported,
} from "../../src/node/artifact";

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
});
