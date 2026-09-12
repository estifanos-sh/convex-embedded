import { execFileSync } from "node:child_process";
import { existsSync, readFileSync } from "node:fs";
import { homedir } from "node:os";
import { resolve } from "node:path";

import { environmentValue, workspaceRoot } from "./workspace.ts";

export const androidNdkVersion = "28.1.13356709";
export const cargoNdkVersion = "3.5.4";
export const iosTargetTriples = ["aarch64-apple-ios", "aarch64-apple-ios-sim"] as const;
export const androidAbis = ["arm64-v8a", "armeabi-v7a", "x86", "x86_64"] as const;

export interface MobilePrerequisite {
  readonly fix: string;
  readonly missing: string;
}

export interface MobileToolchain {
  readonly androidNdk: string | Error;
  readonly androidSdk: string | undefined;
  readonly cargoNdk: Error | undefined;
  readonly developerDir: string | undefined;
  readonly iosSdk: Error | undefined;
  readonly platform: NodeJS.Platform;
  readonly rustTargets: readonly string[] | Error;
  readonly sdkmanager: string | undefined;
  readonly xcodeApp: string | undefined;
}

const xcodeApps = ["/Applications/Xcode.app", "/Applications/Xcode-beta.app"];
const defaultXcode = xcodeApps[0] as string;

export function androidNdk(): string {
  const path = environmentValue("ANDROID_NDK_HOME") ?? environmentValue("ANDROID_NDK_ROOT");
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

export function mobileRustTargets(): string[] {
  const toolchain = readFileSync(resolve(workspaceRoot, "rust-toolchain.toml"), "utf8");
  const declared = /targets\s*=\s*\[([^\]]*)\]/.exec(toolchain)?.[1] ?? "";
  return [...declared.matchAll(/"([^"]+)"/g)]
    .map((match) => match[1] as string)
    .filter((target) => target.includes("-apple-ios") || target.includes("-android"));
}

export function verifyAndroidToolchain(ndk = androidNdk()): void {
  verifyCargoNdk();
  verifyAndroidNdk(ndk);
}

export function verifyCargoNdk(): void {
  let version: string;
  try {
    version = read("cargo", ["ndk", "--version"], true) ?? "";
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

export function mobileSlices<Slice extends string>(all: readonly Slice[]): Slice[] {
  const requested = environmentValue("CONVEX_EMBEDDED_MOBILE_SLICES");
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

export function probeMobileToolchain(): MobileToolchain {
  const sdk = androidSdk();
  return {
    androidNdk: attempt(() => {
      const ndk = androidNdk();
      verifyAndroidNdk(ndk);
      return ndk;
    }),
    androidSdk: sdk,
    cargoNdk: refusal(verifyCargoNdk),
    developerDir: read("xcode-select", ["-p"])?.trim(),
    iosSdk: refusal(() => {
      read("xcrun", ["--sdk", "iphoneos", "--show-sdk-path"], true);
    }),
    platform: process.platform,
    rustTargets: attempt(() =>
      (read("rustup", ["target", "list", "--installed"], true) ?? "")
        .split("\n")
        .map((line) => line.trim())
        .filter(Boolean),
    ),
    sdkmanager: sdk ? sdkmanagerOf(sdk) : undefined,
    xcodeApp: xcodeApps.find((app) => existsSync(app)),
  };
}

export function mobilePrerequisites(toolchain: MobileToolchain): MobilePrerequisite[] {
  const prerequisites: MobilePrerequisite[] = [];

  if (toolchain.rustTargets instanceof Error) {
    prerequisites.push({
      fix: "curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh",
      missing:
        "rustup could not list its installed targets, so the targets rust-toolchain.toml pins " +
        `are unverified: ${first(toolchain.rustTargets)}`,
    });
  } else {
    const absent = mobileRustTargets().filter(
      (target) => !(toolchain.rustTargets as readonly string[]).includes(target),
    );
    if (absent.length > 0) {
      prerequisites.push({
        fix: `rustup target add ${absent.join(" ")}`,
        missing: `Rust targets ${absent.join(", ")}, pinned in rust-toolchain.toml, are not installed.`,
      });
    }
  }

  if (toolchain.platform === "darwin" && toolchain.iosSdk) {
    const developer = `${toolchain.xcodeApp ?? defaultXcode}/Contents/Developer`;
    prerequisites.push({
      fix: `sudo xcode-select -s ${developer}`,
      missing: toolchain.xcodeApp
        ? `The iphoneos SDK is not reachable from the active developer directory ` +
          `${toolchain.developerDir ?? "(unset)"}: ${first(toolchain.iosSdk)}`
        : "Xcode is not installed, and the Command Line Tools carry no iphoneos SDK. Install " +
          `Xcode from the App Store, then point the developer directory at it: ${first(toolchain.iosSdk)}`,
    });
  }

  if (toolchain.androidNdk instanceof Error) {
    if (toolchain.androidSdk === undefined) {
      prerequisites.push({
        fix: "brew install --cask android-commandlinetools",
        missing:
          "No Android SDK was found. The mobile build resolves ANDROID_HOME, ANDROID_SDK_ROOT, " +
          "an Android Studio installation, or the Homebrew command-line tools.",
      });
    }
    prerequisites.push({
      fix: `${toolchain.sdkmanager ?? "sdkmanager"} --install "ndk;${androidNdkVersion}"`,
      missing: first(toolchain.androidNdk),
    });
  }

  if (toolchain.cargoNdk) {
    prerequisites.push({
      fix: `cargo install cargo-ndk --version ${cargoNdkVersion} --locked --force`,
      missing: first(toolchain.cargoNdk),
    });
  }

  return prerequisites;
}

export function mobileToolchainReport(prerequisites: readonly MobilePrerequisite[]): string {
  if (prerequisites.length === 0) {
    return "Mobile toolchain ready: every prerequisite the iOS and Android artifact builds pin is present.";
  }
  const lines = [
    `Mobile toolchain preflight found ${prerequisites.length} unmet ` +
      `${prerequisites.length === 1 ? "prerequisite" : "prerequisites"}. Nothing was installed or ` +
      "changed — each fix below is yours to run:",
    "",
  ];
  prerequisites.forEach((prerequisite, index) => {
    lines.push(`  ${index + 1}. ${prerequisite.missing}`, `     ${prerequisite.fix}`, "");
  });
  lines.push("Re-run `vp run setup:mobile` to check them again.");
  return lines.join("\n");
}

export function reportMobileToolchain(): void {
  const prerequisites = mobilePrerequisites(probeMobileToolchain());
  const report = mobileToolchainReport(prerequisites);
  if (prerequisites.length === 0) console.log(report);
  else console.error(report);
}

function androidSdkCandidates(): string[] {
  const configured = environmentValue("ANDROID_HOME") ?? environmentValue("ANDROID_SDK_ROOT");
  return [
    ...(configured ? [configured] : []),
    resolve(homedir(), "Library/Android/sdk"),
    resolve(homedir(), "Android/Sdk"),
    "/opt/homebrew/share/android-commandlinetools",
    "/usr/local/share/android-commandlinetools",
  ];
}

function sdkmanagerOf(sdk: string): string | undefined {
  return ["cmdline-tools/latest/bin", "cmdline-tools/bin", "tools/bin"]
    .map((directory) => resolve(sdk, directory, "sdkmanager"))
    .find(existsSync);
}

function attempt<T>(probe: () => T): T | Error {
  try {
    return probe();
  } catch (error) {
    return asError(error);
  }
}

function refusal(probe: () => void): Error | undefined {
  const result = attempt(probe);
  return result instanceof Error ? result : undefined;
}

function read(command: string, args: string[], required = false): string | undefined {
  try {
    return execFileSync(command, args, {
      cwd: workspaceRoot,
      encoding: "utf8",
      stdio: ["ignore", "pipe", "pipe"],
    });
  } catch (error) {
    if (required) throw asError(error);
    return undefined;
  }
}

function asError(error: unknown): Error {
  return error instanceof Error ? error : new Error(String(error));
}

function first(error: Error): string {
  const stderr = (error as { stderr?: unknown }).stderr;
  const text = typeof stderr === "string" && stderr.trim() ? stderr : error.message;
  return text.trim().split("\n")[0] as string;
}
