import { mkdtempSync, mkdirSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";

import { afterAll, describe, expect, test } from "vitest";

import {
  androidNdkVersion,
  cargoNdkVersion,
  iosTargetTriples,
  mobilePrerequisites,
  mobileRustTargets,
  mobileToolchainReport,
  type MobileToolchain,
  verifyAndroidNdk,
} from "../../../../config/mobile.js";

const scratch: string[] = [];

afterAll(() => {
  for (const path of scratch) rmSync(path, { recursive: true, force: true });
});

function satisfied(overrides: Partial<MobileToolchain> = {}): MobileToolchain {
  return {
    androidNdk: "/opt/android/sdk/ndk/28.1.13356709",
    androidSdk: "/opt/android/sdk",
    cargoNdk: undefined,
    developerDir: "/Applications/Xcode.app/Contents/Developer",
    iosSdk: undefined,
    platform: "darwin",
    rustTargets: mobileRustTargets(),
    sdkmanager: "/opt/android/sdk/cmdline-tools/latest/bin/sdkmanager",
    xcodeApp: "/Applications/Xcode.app",
    ...overrides,
  };
}

function report(overrides: Partial<MobileToolchain>): string {
  return mobileToolchainReport(mobilePrerequisites(satisfied(overrides)));
}

function ndkAt(revision: string): string {
  const root = mkdtempSync(join(tmpdir(), "convex-embedded-ndk-"));
  scratch.push(root);
  mkdirSync(root, { recursive: true });
  writeFileSync(
    join(root, "source.properties"),
    `Pkg.Desc = Android NDK\nPkg.Revision = ${revision}\n`,
  );
  return root;
}

function raised(probe: () => void): Error {
  try {
    probe();
  } catch (error) {
    return error as Error;
  }
  throw new Error("the probe was expected to fail.");
}

describe("the mobile targets rust-toolchain.toml pins", () => {
  test("names every Apple and Android triple the artifacts are built from", () => {
    expect(mobileRustTargets()).toEqual([
      ...iosTargetTriples,
      "aarch64-linux-android",
      "armv7-linux-androideabi",
      "i686-linux-android",
      "x86_64-linux-android",
    ]);
  });
});

describe("the mobile toolchain preflight", () => {
  test("finds nothing on a machine that holds every pinned prerequisite", () => {
    expect(mobilePrerequisites(satisfied())).toEqual([]);
    expect(mobileToolchainReport([])).toMatch(/ready/);
  });

  test("names the missing Rust targets and the `rustup target add` that installs them", () => {
    const installed = mobileRustTargets().filter((target) => !target.includes("-apple-ios"));
    const text = report({ rustTargets: installed });
    expect(text).toContain("aarch64-apple-ios, aarch64-apple-ios-sim");
    expect(text).toContain("rust-toolchain.toml");
    expect(text).toContain("rustup target add aarch64-apple-ios aarch64-apple-ios-sim");
  });

  test("names the iphoneos SDK refusal and the developer directory switch that fixes it", () => {
    const text = report({
      developerDir: "/Library/Developer/CommandLineTools",
      iosSdk: new Error('xcrun: error: SDK "iphoneos" cannot be located'),
    });
    expect(text).toContain("/Library/Developer/CommandLineTools");
    expect(text).toContain("xcode-select -s /Applications/Xcode.app/Contents/Developer");
  });

  test("says nothing about Xcode where there is no Xcode to switch", () => {
    const text = report({
      iosSdk: new Error('xcrun: error: SDK "iphoneos" cannot be located'),
      platform: "linux",
    });
    expect(text).not.toContain("xcode-select");
    expect(text).toMatch(/ready/);
  });

  test("names the pinned NDK revision the resolver refused, and the sdkmanager that installs it", () => {
    const wrong = ndkAt("27.0.12077973");
    const text = report({ androidNdk: raised(() => verifyAndroidNdk(wrong)) });
    expect(text).toContain(androidNdkVersion);
    expect(text).toContain("27.0.12077973");
    expect(text).toContain(
      `/opt/android/sdk/cmdline-tools/latest/bin/sdkmanager --install "ndk;${androidNdkVersion}"`,
    );
  });

  test("asks for the SDK before the NDK when the machine has neither", () => {
    const missing = join(tmpdir(), "convex-embedded-absent-ndk");
    const text = report({
      androidNdk: raised(() => verifyAndroidNdk(missing)),
      androidSdk: undefined,
      sdkmanager: undefined,
    });
    expect(text).toContain("brew install --cask android-commandlinetools");
    expect(text).toContain(`sdkmanager --install "ndk;${androidNdkVersion}"`);
  });

  test("names the pinned cargo-ndk release and the `cargo install` that pins it", () => {
    const text = report({
      cargoNdk: new Error(`cargo-ndk ${cargoNdkVersion} is required; received cargo-ndk 3.4.0`),
    });
    expect(text).toContain("cargo-ndk 3.4.0");
    expect(text).toContain(`cargo install cargo-ndk --version ${cargoNdkVersion} --locked --force`);
  });

  test("reports every unmet prerequisite in one pass rather than the first one", () => {
    const prerequisites = mobilePrerequisites(
      satisfied({
        androidNdk: new Error(`Android NDK ${androidNdkVersion} was not found.`),
        cargoNdk: new Error(`cargo-ndk ${cargoNdkVersion} is required; it is not installed.`),
        iosSdk: new Error('xcrun: error: SDK "iphoneos" cannot be located'),
        rustTargets: [],
      }),
    );
    expect(prerequisites).toHaveLength(4);
    expect(mobileToolchainReport(prerequisites)).toMatch(/4\./);
  });
});
