import { describe, expect, test } from "vitest";

import { CURRENT_WIRE_CONTRACT_ID } from "../../src/contract/wire";
import { Artifact, type ArtifactHost } from "../../src/storage/artifact";
import { CURRENT_STORAGE_BINDING_CONTRACT_ID } from "../../src/storage/contract";
import { forged } from "../testkit/value";

const contracts = {
  bindingContractId: () => CURRENT_STORAGE_BINDING_CONTRACT_ID,
  contractId: () => CURRENT_WIRE_CONTRACT_ID,
};
const addon = { ...contracts, Store: { open: () => undefined } };

/** A host whose `require` answers only the listed specifiers, recording every resolution. */
function host(
  overrides: Partial<ArtifactHost>,
  present: Record<string, unknown> = {},
): ArtifactHost & { resolved: string[] } {
  const resolved: string[] = [];
  const resolve = (specifier: string): string => {
    resolved.push(specifier);
    if (!(specifier in present)) throw new Error(`Cannot find module '${specifier}'`);
    return specifier;
  };
  return {
    platform: "darwin",
    arch: "arm64",
    explicit: undefined,
    require: forged(Object.assign((path: string) => present[path], { resolve })),
    trace: () => undefined,
    resolved,
    ...overrides,
  };
}

describe("native artifact hosts", () => {
  test("tries the platform package, then the packaged and workspace addons, in order", () => {
    const linux = host({ platform: "linux", arch: "x64" });
    expect(() => Artifact.open(linux)).toThrow(
      expect.objectContaining({ code: "EMBEDDED_RUNTIME" }),
    );
    expect(linux.resolved).toEqual([
      "@estifanos-sh/convex-embedded-linux-x64-gnu/convex-embedded.node",
      "./native/linux-x64-gnu/convex-embedded.node",
      "../../dist/native/linux-x64-gnu/convex-embedded.node",
      "@estifanos-sh/convex-embedded-linux-x64-musl/convex-embedded.node",
      "./native/linux-x64-musl/convex-embedded.node",
      "../../dist/native/linux-x64-musl/convex-embedded.node",
    ]);
    const win = host(
      { platform: "win32", arch: "x64" },
      { "./native/win32-x64/convex-embedded.node": addon },
    );
    expect(Artifact.open(win).module).toBe(addon);
    expect(win.resolved).toHaveLength(2);
  });

  test("requires an explicitly supplied artifact on Intel macOS", () => {
    expect(() => Artifact.open(host({ platform: "darwin", arch: "x64" }))).toThrow(
      expect.objectContaining({ code: "EMBEDDED_RUNTIME" }),
    );
    expect(
      Artifact.open(
        host(
          { platform: "darwin", arch: "x64", explicit: "/opt/a.node" },
          { "/opt/a.node": addon },
        ),
      ).module,
    ).toBe(addon);
  });

  test("accepts only an absolute .node override, and nothing else once one is named", () => {
    for (const explicit of ["/opt/convex-embedded.node", "C:\\addons\\convex-embedded.node"]) {
      const named = host({ explicit }, { [explicit]: addon });
      expect(Artifact.open(named).module).toBe(addon);
      expect(named.resolved).toEqual([]);
    }
    for (const explicit of [
      "./convex-embedded.node",
      "dist/native/convex-embedded.node",
      "/opt/convex-embedded.dylib",
    ]) {
      expect(() => Artifact.open(host({ explicit }))).toThrow(
        expect.objectContaining({ code: "EMBEDDED_RUNTIME" }),
      );
    }
    const stale = host(
      { explicit: "/opt/stale.node" },
      { "/opt/stale.node": { ...addon, bindingContractId: () => "sha256:stale" } },
    );
    expect(() => Artifact.open(stale)).toThrow(
      expect.objectContaining({ code: "EMBEDDED_RUNTIME" }),
    );
    expect(stale.resolved).toEqual([]);
  });
});

describe("native artifact validation", () => {
  test("accepts a module speaking both compiled-in contracts", () => {
    expect(Artifact.decode(addon, "probe").module).toBe(addon);
  });

  test("refuses a module that declares no binding contract", () => {
    expect(() =>
      Artifact.decode({ Store: addon.Store, contractId: contracts.contractId }, "probe"),
    ).toThrow(expect.objectContaining({ code: "EMBEDDED_RUNTIME" }));
  });

  test("refuses a stale binding contract", () => {
    expect(() =>
      Artifact.decode({ ...addon, bindingContractId: () => "sha256:stale" }, "probe"),
    ).toThrow(expect.objectContaining({ code: "EMBEDDED_RUNTIME" }));
  });

  test("refuses a stale wire contract", () => {
    expect(() => Artifact.decode({ ...addon, contractId: () => "sha256:stale" }, "probe")).toThrow(
      expect.objectContaining({ code: "EMBEDDED_RUNTIME" }),
    );
  });

  test("refuses a module without a store constructor", () => {
    expect(() => Artifact.decode(contracts, "probe")).toThrow(
      expect.objectContaining({ code: "EMBEDDED_RUNTIME" }),
    );
  });
});
