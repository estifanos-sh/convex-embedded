import { execFileSync } from "node:child_process";
import { existsSync, readFileSync } from "node:fs";
import { homedir, tmpdir } from "node:os";
import { resolve } from "node:path";

import { readFlag, readValue, repoRoot } from "./read.ts";

/** Cargo's shared out-of-tree target directory, kept off the package root. */
export function cargoTargetDir(): string {
  const configured = readValue("CARGO_TARGET_DIR");
  return configured ? resolve(repoRoot, configured) : resolve(tmpdir(), "embedded-target");
}

export function skipWasmOpt(): boolean {
  return readFlag("CONVEX_EMBEDDED_SKIP_WASM_OPT");
}

/** The pinned Android NDK root, required by the mobile artifact toolchain. */
export function androidNdk(): string {
  const path = readValue("ANDROID_NDK_HOME") ?? readValue("ANDROID_NDK_ROOT");
  if (path) return path;
  const pinned = androidSdkCandidates()
    .map((sdk) => resolve(sdk, "ndk", androidNdkVersion))
    .find((candidate) => existsSync(resolve(candidate, "source.properties")));
  if (pinned) return pinned;
  throw new Error(
    `Android NDK ${androidNdkVersion} was not found. Set ANDROID_NDK_HOME, or install the ` +
      "pinned NDK under ANDROID_HOME/ANDROID_SDK_ROOT.",
  );
}

/** Resolve an explicit SDK first, then standard Android Studio and Homebrew installations. */
export function androidSdk(): string | undefined {
  const candidates = androidSdkCandidates();
  return (
    candidates.find((sdk) =>
      existsSync(resolve(sdk, "ndk", androidNdkVersion, "source.properties")),
    ) ??
    candidates.find((sdk) => existsSync(resolve(sdk, "cmdline-tools"))) ??
    candidates.find(existsSync)
  );
}

function androidSdkCandidates(): string[] {
  const configured = readValue("ANDROID_HOME") ?? readValue("ANDROID_SDK_ROOT");
  return [
    ...(configured ? [configured] : []),
    resolve(homedir(), "Library/Android/sdk"),
    resolve(homedir(), "Android/Sdk"),
    "/opt/homebrew/share/android-commandlinetools",
    "/usr/local/share/android-commandlinetools",
  ];
}

/** Resolve JDK 17 from the environment or Homebrew without requiring a privileged macOS install. */
export function javaHome(): string | undefined {
  const configured = readValue("JAVA_HOME");
  if (configured) return configured;
  return [
    "/opt/homebrew/opt/openjdk@17/libexec/openjdk.jdk/Contents/Home",
    "/usr/local/opt/openjdk@17/libexec/openjdk.jdk/Contents/Home",
  ].find(existsSync);
}

/** The Android NDK revision pinned across the mobile artifact build and the EAS pre-install hook. */
export const androidNdkVersion = "28.1.13356709";

/** The cargo-ndk release pinned for reproducible Android artifact builds. */
export const cargoNdkVersion = "3.5.4";

/** The Apple target triples the iOS XCFramework is assembled from. */
export const iosTargetTriples = ["aarch64-apple-ios", "aarch64-apple-ios-sim"] as const;

/** The Android ABIs the mobile shared libraries are built for. */
export const androidAbis = ["arm64-v8a", "armeabi-v7a", "x86", "x86_64"] as const;

/**
 * The mobile target triples `rust-toolchain.toml` pins, read from the file rustup installs them
 * from so the preflight cannot disagree with the toolchain about which targets a build needs.
 */
export function mobileRustTargets(): string[] {
  const toolchain = readFileSync(resolve(repoRoot, "rust-toolchain.toml"), "utf8");
  const declared = /targets\s*=\s*\[([^\]]*)\]/.exec(toolchain)?.[1] ?? "";
  return [...declared.matchAll(/"([^"]+)"/g)]
    .map((match) => match[1] as string)
    .filter((target) => target.includes("-apple-ios") || target.includes("-android"));
}

/** Assert the pinned cargo-ndk and the pinned Android NDK are the ones an Android build will use. */
export function verifyAndroidToolchain(ndk = androidNdk()): void {
  verifyCargoNdk();
  verifyAndroidNdk(ndk);
}

export function verifyCargoNdk(): void {
  let version: string;
  try {
    version = execFileSync("cargo", ["ndk", "--version"], {
      cwd: repoRoot,
      encoding: "utf8",
      stdio: ["ignore", "pipe", "pipe"],
    });
  } catch {
    throw new Error(`cargo-ndk ${cargoNdkVersion} is required; it is not installed.`);
  }
  if (!version.includes(cargoNdkVersion)) {
    throw new Error(`cargo-ndk ${cargoNdkVersion} is required; received ${version.trim()}`);
  }
}

export function verifyAndroidNdk(ndk: string): void {
  const properties = resolve(ndk, "source.properties");
  if (!existsSync(properties)) {
    throw new Error(`Android NDK ${androidNdkVersion} is required; ${ndk} is not an NDK.`);
  }
  const revision = /Pkg\.Revision\s*=\s*(\S+)/.exec(readFileSync(properties, "utf8"))?.[1];
  if (revision !== androidNdkVersion) {
    throw new Error(
      `Android NDK ${androidNdkVersion} is required; ${ndk} is ${revision ?? "an unknown revision"}.`,
    );
  }
}

/**
 * Narrow a mobile build to the slices named by `CONVEX_EMBEDDED_MOBILE_SLICES` — Apple target
 * triples for iOS, ABI names for Android. Per-push CI requests one slice per platform; local and
 * release builds leave it unset and produce the whole set.
 */
export function mobileSlices<Slice extends string>(all: readonly Slice[]): Slice[] {
  const requested = readValue("CONVEX_EMBEDDED_MOBILE_SLICES");
  if (!requested) return [...all];
  const selected = requested.split(",").map((part) => part.trim());
  const slices = all.filter((slice) => selected.includes(slice));
  if (slices.length !== selected.length) {
    throw new Error(
      `CONVEX_EMBEDDED_MOBILE_SLICES must name distinct slices from ${all.join(", ")}; ` +
        `received ${requested}.`,
    );
  }
  return slices;
}

/**
 * The workspace `vp`, never `PATH`'s.
 *
 * A globally installed `vp` resolves TypeScript from its own location rather than the project's, so
 * `vp pack` cleans `dist/` and then fails, leaving no bundles behind for whatever runs next.
 */
export function workspaceVp(): string {
  return readValue("CONVEX_EMBEDDED_VP") ?? resolve(repoRoot, "node_modules/.bin/vp");
}
