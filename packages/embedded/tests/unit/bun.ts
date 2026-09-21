import { describe, expect, test } from "vitest";

import { BunArtifact } from "../../src/bun/artifact";
import { CURRENT_WIRE_CONTRACT_ID } from "../../src/contract/wire";
import { validateStorageArtifact } from "../../src/storage/artifact";
import { CURRENT_STORAGE_BINDING_CONTRACT_ID } from "../../src/storage/contract";

const contracts = {
  bindingContractId: () => CURRENT_STORAGE_BINDING_CONTRACT_ID,
  contractId: () => CURRENT_WIRE_CONTRACT_ID,
};

describe("Bun native artifact targets", () => {
  test("names one published addon package per target", () => {
    expect(new BunArtifact({ platform: "darwin", arch: "arm64" }).target).toBe("darwin-arm64");
    expect(new BunArtifact({ platform: "linux", arch: "x64" }).target).toBe("linux-x64-gnu");
    expect(new BunArtifact({ platform: "linux", arch: "arm64" }).target).toBe("linux-arm64-gnu");
    expect(new BunArtifact({ platform: "win32", arch: "x64" }).target).toBe("win32-x64");
  });

  test("accepts only an absolute .node override", () => {
    const candidates = (explicit: string) => new BunArtifact({ explicit }).candidates;
    expect(candidates("/opt/convex-embedded.node")).toEqual(["/opt/convex-embedded.node"]);
    expect(candidates("C:\\addons\\convex-embedded.node")).toEqual([
      "C:\\addons\\convex-embedded.node",
    ]);
    for (const relative of [
      "./convex-embedded.node",
      "dist/native/convex-embedded.node",
      "/opt/convex-embedded.dylib",
    ]) {
      expect(() => candidates(relative)).toThrow("absolute path to a .node artifact");
    }
  });
});

describe("Bun native artifact validation", () => {
  test("accepts a module speaking both compiled-in contracts", () => {
    const candidate = { ...contracts, Store: { open: () => undefined } };
    expect(validateStorageArtifact(candidate, "probe")).toBe(candidate);
  });

  test("refuses a module that declares no binding contract", () => {
    expect(() =>
      validateStorageArtifact(
        { Store: { open: () => undefined }, contractId: contracts.contractId },
        "probe",
      ),
    ).toThrow("did not export bindingContractId");
  });

  test("refuses a stale binding contract", () => {
    expect(() =>
      validateStorageArtifact(
        { ...contracts, Store: { open: () => undefined }, bindingContractId: () => "sha256:stale" },
        "probe",
      ),
    ).toThrow("binding contract mismatch");
  });

  test("refuses a stale wire contract", () => {
    expect(() =>
      validateStorageArtifact(
        { ...contracts, Store: { open: () => undefined }, contractId: () => "sha256:stale" },
        "probe",
      ),
    ).toThrow("wire contract mismatch");
  });

  test("refuses a module without a store constructor", () => {
    expect(() => validateStorageArtifact(contracts, "probe")).toThrow("did not export Store.open");
  });
});
