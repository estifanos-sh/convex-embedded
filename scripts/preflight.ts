/**
 * The mobile artifact toolchain, checked and reported rather than installed.
 *
 * @remarks
 * Every prerequisite below is already pinned somewhere in this repository, so a clean machine is
 * never missing a decision — only a path that names all of them before a build fails. Building the
 * mobile artifacts on a fresh machine took four rounds, each surfacing exactly one: the Rust
 * targets, the active Xcode developer directory, the pinned Android NDK, and the pinned cargo-ndk.
 * A check that stopped at the first would reproduce those four rounds, so this one collects them.
 *
 * Nothing here installs, switches, or elevates. An SDK download and an Xcode switch are the
 * operator's call and one of them needs `sudo`, so the report names the command and stops there;
 * the only processes it starts are the three read-only version probes.
 */
import { execFileSync } from "node:child_process";
import { existsSync } from "node:fs";
import { resolve } from "node:path";

import {
  androidNdk,
  androidNdkVersion,
  androidSdk,
  cargoNdkVersion,
  mobileRustTargets,
  verifyAndroidNdk,
  verifyCargoNdk,
} from "../config/build.ts";
import { repoRoot } from "../config/read.ts";

export interface MobilePrerequisite {
  /** The exact command the operator runs to satisfy it. */
  readonly fix: string;
  /** What is absent or mismatched, carrying the pinned version wherever one is pinned. */
  readonly missing: string;
}

/** One machine's answers to the probes, separated from the verdicts read off them. */
export interface MobileToolchain {
  /** The resolved and revision-checked NDK root, or the failure resolving it raised. */
  readonly androidNdk: string | Error;
  /** The Android SDK root, absent when the machine has no SDK at all. */
  readonly androidSdk: string | undefined;
  /** The cargo-ndk version failure, or `undefined` when the pinned release answered. */
  readonly cargoNdk: Error | undefined;
  /** The active Xcode developer directory, absent when `xcode-select` did not answer. */
  readonly developerDir: string | undefined;
  /** The `xcrun --sdk iphoneos` failure, or `undefined` when the SDK resolved. */
  readonly iosSdk: Error | undefined;
  readonly platform: NodeJS.Platform;
  /** The target triples rustup reports installed, or the failure running it raised. */
  readonly rustTargets: readonly string[] | Error;
  /** The `sdkmanager` the resolved SDK ships, absent when the fix must name it bare. */
  readonly sdkmanager: string | undefined;
  /** An installed `Xcode.app`, absent when the developer-directory switch has no target yet. */
  readonly xcodeApp: string | undefined;
}

const xcodeApps = ["/Applications/Xcode.app", "/Applications/Xcode-beta.app"];
const defaultXcode = xcodeApps[0] as string;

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

/**
 * Every prerequisite this machine does not meet, in the order the four failed rounds hit them.
 *
 * A prerequisite that belongs to a platform this machine is not is not a finding: a Linux
 * contributor has no Xcode to switch and reporting one would be noise the next reader learns to
 * skip past.
 */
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

/** Print the preflight, loudly where it found something and once where it did not. */
export function reportMobileToolchain(): void {
  const prerequisites = mobilePrerequisites(probeMobileToolchain());
  const report = mobileToolchainReport(prerequisites);
  if (prerequisites.length === 0) console.log(report);
  else console.error(report);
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

/** Read a command's output, treating a missing command as no answer unless the caller needs one. */
function read(command: string, args: string[], required = false): string | undefined {
  try {
    return execFileSync(command, args, {
      cwd: repoRoot,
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

/** The first line of a failure, so a multi-line stderr does not swallow the fix printed under it. */
function first(error: Error): string {
  const stderr = (error as { stderr?: unknown }).stderr;
  const text = typeof stderr === "string" && stderr.trim() ? stderr : error.message;
  return text.trim().split("\n")[0] as string;
}
