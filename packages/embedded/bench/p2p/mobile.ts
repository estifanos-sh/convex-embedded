// The notes demo's Android (Kotlin) and React Native builds for the pair harness (`bench/p2p.ts`),
// and the Android host: an emulator of its own a device, booted read-only so each run starts from a
// fresh install, driven by the demos' drills and read from logcat.
import { spawn, type ChildProcess } from "node:child_process";
import { copyFileSync, mkdirSync, readdirSync } from "node:fs";
import { join } from "node:path";
import { createInterface } from "node:readline";

import { exec, Lines, ROOT, type Host } from "./host.ts";

const SDK = process.env.ANDROID_HOME ?? process.env.ANDROID_SDK_ROOT ?? "";
const ADB = join(SDK, "platform-tools/adb");
/** Emulator console ports clear of 5554 and 5556, where a person's own emulators usually run. */
const CONSOLE = { a: 5584, b: 5586 } as const;
const NATIVE = join(ROOT, "demos/notes/native");

/**
 * Each app a run installs, built once for the hop it dials, one build at a time: the Kotlin demo
 * and React Native's prebuild write into their own trees.
 */
export class Builds {
  private queue: Promise<unknown> = Promise.resolve();
  private readonly made = new Map<string, Promise<string>>();

  private readonly key: string;
  private readonly target: string;

  constructor(key: string, target: string) {
    this.key = key;
    this.target = target;
  }

  /** The Kotlin demo for device `name`, dialing `hop`. */
  kotlin(name: string, hop: string): Promise<string> {
    return this.once(`kotlin-${name}`, async () => {
      const project = join(ROOT, "demos/notes/android");
      await exec("gradle", [
        "-p",
        project,
        "assembleRelease",
        "-q",
        `-PdeploymentUrl=${hop}`,
        `-PapplicationIdSuffix=.p2p${name}`,
        `-PsigningKeyFile=${this.key}`,
      ]);
      return this.keep(join(project, "build/outputs/apk/release"), `kotlin-${name}.apk`);
    });
  }

  /** React Native's demo for Android device `name`, dialing `hop`. */
  android(name: string, hop: string): Promise<string> {
    return this.once(`native-${name}`, async () => {
      const env = this.native(hop, { CONVEX_EMBEDDED_DEMO_SUFFIX: `.p2p${name}` });
      await this.prebuild("android", env);
      await exec("./gradlew", ["assembleRelease", "-q"], { cwd: join(NATIVE, "android"), env });
      return this.keep(join(NATIVE, "android/app/build/outputs/apk/release"), `native-${name}.apk`);
    });
  }

  /** React Native's demo for the simulator, dialing `hop`. */
  ios(hop: string): Promise<string> {
    return this.once("native-ios", async () => {
      const env = this.native(hop, {});
      await this.prebuild("ios", env);
      await exec("pod", ["install"], { cwd: join(NATIVE, "ios"), env });
      const derived = join(this.target, "native-ios");
      await exec(
        "xcodebuild",
        [
          "-workspace",
          "ios/ConvexEmbedded.xcworkspace",
          "-scheme",
          "ConvexEmbedded",
          "-configuration",
          "Release",
          "-sdk",
          "iphonesimulator",
          "-arch",
          "arm64",
          "-derivedDataPath",
          derived,
          "-quiet",
          "build",
        ],
        { cwd: NATIVE, env },
      );
      return join(derived, "Build/Products/Release-iphonesimulator/ConvexEmbedded.app");
    });
  }

  /** What React Native's bundle bakes: the hop, no telemetry site, the pack's key. */
  private native(hop: string, more: Record<string, string>): Record<string, string> {
    return {
      CI: "1",
      NODE_ENV: "production",
      EXPO_PUBLIC_CONVEX_URL: hop,
      EXPO_PUBLIC_CONVEX_SITE_URL: "",
      CONVEX_EMBEDDED_SIGNING_KEY_FILE: this.key,
      ...more,
    };
  }

  private prebuild(platform: string, env: Record<string, string>): Promise<string> {
    return exec(
      join(ROOT, "node_modules/.bin/vp"),
      ["exec", "expo", "prebuild", "--platform", platform, "--clean", "--no-install"],
      { cwd: NATIVE, env },
    );
  }

  /** The one APK a build wrote under `directory`, copied out before the next build overwrites it. */
  private keep(directory: string, name: string): string {
    const apk = readdirSync(directory).find((file) => file.endsWith(".apk"));
    if (apk === undefined) throw new Error(`no APK under ${directory}`);
    mkdirSync(this.target, { recursive: true });
    const kept = join(this.target, name);
    copyFileSync(join(directory, apk), kept);
    return kept;
  }

  private once(key: string, make: () => Promise<string>): Promise<string> {
    const made = this.made.get(key);
    if (made !== undefined) return made;
    const next = this.queue.then(make);
    this.queue = next.catch(() => undefined);
    this.made.set(key, next);
    return next;
  }
}

/** How the harness's steps reach an installed demo, and the logcat tag its drill logs under. */
export interface Drill {
  readonly tag: string;
  /** The `am` arguments that hand `steps` to `bundle` as `user`; `first` on the device's first launch. */
  start(bundle: string, user: string, steps: string[], first: boolean): string[];
}

/** The Kotlin demo: a launch extra of `;`-joined steps, which sign in with `signin:`. */
export const kotlinDrill: Drill = {
  tag: "perf",
  start: (bundle, user, steps, first) => [
    "start",
    "-n",
    `${bundle}/dev.convex.embedded.notes.NotesActivity`,
    "-e",
    "drill",
    (first ? [`signin:${user}`, ...steps] : steps).join(";"),
  ],
};

/** React Native's demo: a drill link, each `:`-part of a step percent-encoded. */
export const nativeDrill: Drill = {
  tag: "drill",
  start: (bundle, user, steps) => [
    "start",
    "-a",
    "android.intent.action.VIEW",
    "-d",
    `convex-embedded-demo://drill/${[`name:${user}`, ...steps]
      .map((step) => step.split(":").map(encodeURIComponent).join(":"))
      .join(",")}`,
    bundle,
  ],
};

/** A device shell's word for `text`, which `adb shell` hands that shell whole. */
const quoted = (text: string): string => `'${text.replace(/'/g, `'\\''`)}'`;

/**
 * The demo on an emulator of its own: booted read-only for the run, so its writes are dropped at
 * exit, and killed after it. The relay the deployment names is on the host's loopback, which the
 * emulator reaches through `adb reverse`; the hop it dials is baked as the host's 10.0.2.2.
 */
export class AndroidHost implements Host {
  readonly lines = new Lines();
  private launched = false;

  readonly name: string;
  private readonly serial: string;
  private readonly bundle: string;
  private readonly user: string;
  private readonly drill: Drill;
  private readonly emulator: ChildProcess;
  private readonly stream: ChildProcess;
  private skew: number;

  /**
   * `skew` is how far the guest's clock runs ahead of this machine's, in ms: each line's time is
   * moved onto this machine's clock, so a span between two devices' lines is one clock's.
   */
  private constructor(
    name: string,
    serial: string,
    bundle: string,
    user: string,
    drill: Drill,
    emulator: ChildProcess,
    stream: ChildProcess,
    skew: number,
  ) {
    this.name = name;
    this.serial = serial;
    this.bundle = bundle;
    this.user = user;
    this.drill = drill;
    this.emulator = emulator;
    this.stream = stream;
    this.skew = skew;
    createInterface({ input: stream.stdout ?? process.stdin }).on("line", (raw) => {
      const parts = /^\s*(\d+\.\d+)\s+\d+\s+\d+\s+[VDIWEF]\s+[^:]*?:\s?(.*)$/.exec(raw);
      if (parts !== null)
        this.lines.push({ at: Number(parts[1]) * 1000 - this.skew, message: parts[2] ?? "" });
    });
  }

  /** The guest's clock drifts from this machine's over a run: measured again for the lines next. */
  async clock(): Promise<void> {
    this.skew = await AndroidHost.skew(this.serial);
  }

  static async open(
    name: "a" | "b",
    apk: string,
    user: string,
    drill: Drill,
    relay: string,
  ): Promise<AndroidHost> {
    const emulator = join(SDK, "emulator/emulator");
    const avd =
      process.env.P2P_AVD ??
      (await exec(emulator, ["-list-avds"])).split("\n").find((line) => line.trim() !== "");
    if (avd === undefined) throw new Error("no Android virtual device: create one or set P2P_AVD");
    const port = CONSOLE[name];
    const serial = `emulator-${port}`;
    const adb = (...args: string[]) => exec(ADB, ["-s", serial, ...args]);
    await adb("wait-for-disconnect");
    const child = spawn(
      emulator,
      [
        "-avd",
        avd,
        "-port",
        String(port),
        "-read-only",
        "-no-snapshot",
        "-no-window",
        "-no-audio",
        "-no-boot-anim",
        "-gpu",
        "swiftshader_indirect",
      ],
      { stdio: "ignore" },
    );
    try {
      await AndroidHost.boot(serial, child);
      await adb("install", "-r", apk);
      const bundle = (
        await exec(join(SDK, "build-tools", AndroidHost.tools(), "aapt2"), [
          "dump",
          "packagename",
          apk,
        ])
      ).trim();
      await adb("reverse", `tcp:${new URL(relay).port}`, `tcp:${new URL(relay).port}`);
      const skew = await AndroidHost.skew(serial);
      // The Kotlin host's socket marks: dialed, connected, sent before the first frame, framed.
      await adb("shell", "setprop", "log.tag.ConvexEmbedded", "D");
      await adb("logcat", "-c");
      const stream = spawn(
        ADB,
        ["-s", serial, "logcat", "-v", "epoch", "-s", `${drill.tag}:I`, "ConvexEmbedded:D"],
        {
          stdio: ["ignore", "pipe", "ignore"],
        },
      );
      return new AndroidHost(name, serial, bundle, user, drill, child, stream, skew);
    } catch (error) {
      await adb("emu", "kill").catch(() => "");
      child.kill();
      await adb("wait-for-disconnect").catch(() => "");
      throw error;
    }
  }

  /**
   * Waits for `serial` to finish booting. adb lists an emulator before its daemon answers and can
   * drop the first connection (`error: closed`), so the wait is taken again while the emulator runs.
   */
  private static async boot(serial: string, emulator: ChildProcess): Promise<void> {
    for (;;) {
      if (emulator.exitCode !== null || emulator.signalCode !== null)
        throw new Error(`${serial} exited before it booted`);
      const booted = await exec(ADB, [
        "-s",
        serial,
        "wait-for-device",
        "shell",
        'while [ "$(getprop sys.boot_completed)" != "1" ]; do sleep 1; done; echo booted',
      ]).catch(() => "");
      if (booted.includes("booted")) return;
    }
  }

  /**
   * How far the guest's clock runs ahead of this machine's, in ms: the median of several reads of
   * it, each set against the midpoint of the host times around its round trip. The reads go to one
   * shell held open for them: a fresh `adb shell` spends its client's start and the session's setup
   * before the guest reads its clock and little after, which moves every read past the midpoint.
   */
  private static async skew(serial: string): Promise<number> {
    const shell = spawn(ADB, ["-s", serial, "shell"], { stdio: ["pipe", "pipe", "ignore"] });
    const lines = createInterface({ input: shell.stdout ?? process.stdin });
    const next = () => new Promise<string>((resolve) => lines.once("line", resolve));
    try {
      const samples: number[] = [];
      for (let i = 0; i < 8; i++) {
        const before = Date.now();
        const read = next();
        shell.stdin?.write("date +%s%N\n");
        const guest = Number((await read).trim()) / 1e6;
        // The first read also waits on the session's setup.
        if (i > 0) samples.push(guest - (before + Date.now()) / 2);
      }
      return samples.sort((x, y) => x - y)[3] ?? 0;
    } finally {
      lines.close();
      shell.stdin?.end();
      shell.kill();
    }
  }

  /** The newest build-tools the SDK holds, whose `aapt2` reads an APK's package. */
  private static tools(): string {
    const all = readdirSync(join(SDK, "build-tools")).sort();
    const newest = all.at(-1);
    if (newest === undefined) throw new Error(`no build-tools under ${SDK}`);
    return newest;
  }

  async launch(steps: string[]): Promise<void> {
    const words = this.drill.start(this.bundle, this.user, steps, !this.launched).map(quoted);
    this.launched = true;
    await exec(ADB, ["-s", this.serial, "shell", "am", ...words]);
  }

  async close(): Promise<void> {
    this.stream.kill();
    await exec(ADB, ["-s", this.serial, "emu", "kill"]).catch(() => "");
    this.emulator.kill();
    await exec(ADB, ["-s", this.serial, "wait-for-disconnect"]).catch(() => "");
  }
}
