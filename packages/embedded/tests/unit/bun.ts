import { describe, expect, test } from "vitest";

import { bunNativeTarget, absoluteArtifactPath } from "../../src/bun/native";
import { CURRENT_WIRE_CONTRACT_ID } from "../../src/contract/wire";
import { validateStorageArtifact } from "../../src/storage/artifact";
import { CURRENT_STORAGE_BINDING_CONTRACT_ID } from "../../src/storage/contract";

const contracts = {
  bindingContractId: () => CURRENT_STORAGE_BINDING_CONTRACT_ID,
  contractId: () => CURRENT_WIRE_CONTRACT_ID,
};

describe("Bun native artifact targets", () => {
  test("names one published addon package per target", () => {
    expect(bunNativeTarget("darwin", "arm64")).toBe("darwin-arm64");
    expect(bunNativeTarget("linux", "x64")).toBe("linux-x64-gnu");
    expect(bunNativeTarget("linux", "arm64")).toBe("linux-arm64-gnu");
    expect(bunNativeTarget("win32", "x64")).toBe("win32-x64");
  });

  test("accepts only an absolute .node override", () => {
    expect(absoluteArtifactPath("/opt/convex-embedded.node")).toBe("/opt/convex-embedded.node");
    expect(absoluteArtifactPath("C:\\addons\\convex-embedded.node")).toBe(
      "C:\\addons\\convex-embedded.node",
    );
    expect(absoluteArtifactPath("./convex-embedded.node")).toBeUndefined();
    expect(absoluteArtifactPath("dist/native/convex-embedded.node")).toBeUndefined();
    expect(absoluteArtifactPath("/opt/convex-embedded.dylib")).toBeUndefined();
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
