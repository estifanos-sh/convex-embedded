import { existsSync, readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

import { describe, expect, test } from "vitest";

import { requiredPackageFiles } from "../../scripts/publish.js";

const root = join(dirname(fileURLToPath(import.meta.url)), "../..");

describe("Expo package surface", () => {
  test("publishes the JavaScript and native autolinking metadata together", () => {
    const packageJson = JSON.parse(readFileSync(join(root, "package.json"), "utf8")) as {
      exports: Record<string, unknown>;
      files: string[];
      peerDependenciesMeta: Record<string, { optional?: boolean }>;
    };
    const moduleConfig = JSON.parse(
      readFileSync(join(root, "expo-module.config.json"), "utf8"),
    ) as {
      android: { modules: string[] };
      apple: { modules: string[]; podspecPath: string };
    };

    expect(packageJson.exports["./expo"]).toEqual({
      import: "./dist/expo/index.mjs",
      types: "./dist/expo/index.d.mts",
    });
    expect(packageJson.files).toEqual(
      expect.arrayContaining([
        ...requiredPackageFiles(),
        "dist/expo/index.d.mts",
        "expo-module.config.json",
        "ConvexEmbeddedNative.podspec",
      ]),
    );
    expect(
      packageJson.files.filter(
        (path) =>
          ["android", "ios", "native"].includes(path) ||
          (/^(android|ios|native)\//.test(path) && /[*!?[{]/.test(path)),
      ),
    ).toEqual([]);
    expect(packageJson.peerDependenciesMeta.expo?.optional).toBe(true);
    expect(packageJson.peerDependenciesMeta["react-native"]?.optional).toBe(true);
    expect(moduleConfig).toEqual({
      platforms: ["apple", "android"],
      apple: {
        modules: ["ConvexEmbeddedNativeModule"],
        podspecPath: "ConvexEmbeddedNative.podspec",
      },
      android: { modules: ["expo.modules.convexembedded.ConvexEmbeddedNativeModule"] },
    });
  });

  test("packages prebuilts rather than compiling Rust in consumer projects", () => {
    const podspec = readFileSync(join(root, "ConvexEmbeddedNative.podspec"), "utf8");
    const gradle = readFileSync(join(root, "android/build.gradle"), "utf8");
    const mobile = readFileSync(join(root, "scripts/mobile.ts"), "utf8");

    expect(podspec).toContain('s.vendored_frameworks = "native/apple/ConvexEmbedded.xcframework"');
    expect(podspec).toContain('s.platforms = { :ios => "15.1" }');
    expect(mobile).toContain('const iosDeploymentTarget = "15.1"');
    expect(mobile).toContain("IPHONEOS_DEPLOYMENT_TARGET: iosDeploymentTarget");
    expect(gradle).toContain('jniLibs.srcDirs = ["../native/android"]');
    expect(gradle).not.toMatch(/cargo|externalNativeBuild|cmake/i);
  });

  test("carries every port path across the bridge and dispatches each in one table", () => {
    const source = readFileSync(join(root, "src/expo/store.ts"), "utf8");
    const operations = [
      ...source.matchAll(/this\.(?:store\.)?invoke(?:Remote)?\("([a-z][A-Za-z0-9.]*)"/g),
    ].map(([, operation]) => operation);
    const rust = readFileSync(join(root, "../../crates/mobile/src/lib.rs"), "utf8");
    const table = rust.slice(rust.indexOf("const OPERATIONS:"), rust.indexOf("fn dispatch("));
    const rustOperations = [...table.matchAll(/^\s*\("([a-z][A-Za-z0-9.]*)",\s*[a-z_]+\),$/gm)].map(
      ([, operation]) => operation,
    );

    const expected = new Set([
      "setup",
      "commit",
      "clear",
      "identity.read",
      "identity.write",
      "migration.prepare",
      "migration.copy",
      "migration.bind",
      "migration.materialize",
      "migration.unbind",
      "migration.complete",
      "migration.finalize",
      "migration.cutover",
      "migration.delete",
      "migration.policy.read",
      "migration.policy.write",
      "migration.disposition.write",
      "origin.page.read",
      "mutation.write",
      "mutation.fail",
      "doc.read",
      "doc.version.read",
      "doc.page.read",
      "doc.count.read",
      "doc.base.read",
      "local.fields.read",
      "key.page.read",
      "merge.manifest.read",
      "merge.checkpoint.read",
      "merge.effect.read",
      "merge.effect.page.read",
      "merge.materialize.read",
      "merge.observation.read",
      "merge.value.read",
      "merge.field.has",
      "merge.field.read",
      "merge.field.author",
      "merge.field.visibility",
      "merge.change.list",
      "merge.change.cursor",
      "ledger.delete",
      "wal.write",
      "blob.read",
      "blob.write",
      "blob.delete",
      "result.read",
      "result.write",
      "result.delete",
      "id.write",
      "id.read",
      "id.page.read",
      "id.delete",
      "file.write",
      "file.meta.write",
      "file.read",
      "file.delete",
      "upload.write",
      "upload.read",
      "upload.lease.write",
      "upload.complete",
      "upload.delete",
      "schedule.write",
      "schedule.read",
      "schedule.wake.read",
      "schedule.lease.write",
      "schedule.complete",
      "schedule.fail",
      "schedule.cancel",
      "remote.start",
      "remote.next",
      "remote.auth.write",
      "remote.pull",
      "remote.identity",
      "remote.doc.push",
      "remote.scope.write",
      "remote.close",
      "debug.heads.read",
      "debug.doc.read",
      "debug.cursor.read",
      "debug.member.read",
    ]);
    expect(new Set(operations)).toEqual(expected);
    expect(new Set(rustOperations)).toEqual(expected);
    expect(rustOperations).toHaveLength(expected.size);
  });

  test("runs blocking iOS store calls on a concurrent queue", () => {
    const swift = readFileSync(join(root, "ios/ConvexEmbeddedNativeModule.swift"), "utf8");
    expect(swift).toContain("attributes: .concurrent");
    expect(swift).toMatch(/AsyncFunction\("call"\)[\s\S]*?\.runOnQueue\(Self\.storeQueue\)/);
    expect(swift).toMatch(/AsyncFunction\("close"\)[\s\S]*?\.runOnQueue\(Self\.storeQueue\)/);
  });

  test("runs blocking Android store calls on the lifecycle-owned background scope", () => {
    const kotlin = readFileSync(
      join(root, "android/src/main/java/expo/modules/convexembedded/ConvexEmbeddedNativeModule.kt"),
      "utf8",
    );
    expect(kotlin).toMatch(
      /AsyncFunction\("call"\)[\s\S]*?\.runOnQueue\(appContext\.backgroundCoroutineScope\)/,
    );
    expect(kotlin).toMatch(
      /AsyncFunction\("close"\)[\s\S]*?\.runOnQueue\(appContext\.backgroundCoroutineScope\)/,
    );
  });

  test("declares every expected prebuilt artifact path", () => {
    const validation = join(root, "scripts/mobile.ts");

    expect(existsSync(validation)).toBe(true);
    const source = readFileSync(validation, "utf8");
    expect(source).toContain("ConvexEmbedded.xcframework");
    expect(source).toContain("libconvex_embedded_mobile.so");
    expect(source).toContain("assertEmbeddedContractIds(library");
    expect(source).toContain("CURRENT_MOBILE_BRIDGE_CONTRACT_ID");
    expect(source).toContain("CURRENT_STORAGE_BINDING_CONTRACT_ID");
    expect(source).toContain("CURRENT_WIRE_CONTRACT_ID");
    for (const abi of ["arm64-v8a", "armeabi-v7a", "x86", "x86_64"]) {
      expect(source).toContain(abi);
    }
    expect(source).toContain('const command = process.argv[2] ?? "verify"');
  });

  test("rebuilds mobile artifacts before validating the canonical package build", () => {
    const source = readFileSync(join(root, "scripts/build.ts"), "utf8");
    const wasm = source.indexOf('await import("./wasm.ts")');
    const native = source.indexOf('await import("./native.ts")');
    const ios = source.indexOf('["scripts/mobile.ts", "ios"]');
    const android = source.indexOf('["scripts/mobile.ts", "android"]');

    expect(wasm).toBeGreaterThanOrEqual(0);
    expect(native).toBeGreaterThan(wasm);
    expect(ios).toBeGreaterThan(native);
    expect(android).toBeGreaterThan(ios);
    expect(source).not.toContain('await import("./mobile.ts")');
  });
});
