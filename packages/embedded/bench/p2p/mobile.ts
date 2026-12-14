// The notes demo's Android (Kotlin) and React Native builds for the pair harness (`bench/p2p.ts`),
// and the Android host: an emulator of its own a device, booted read-only so each run starts from a
// fresh install, driven by the demos' drills and read from logcat.
import { spawn, type ChildProcess } from "node:child_process";
import { copyFileSync, existsSync, mkdirSync, readdirSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { createInterface } from "node:readline";

import { exec, Lines, ROOT, type Host } from "./host.ts";
import { PASSKEYS } from "./passkey.ts";

const SDK = process.env.ANDROID_HOME ?? process.env.ANDROID_SDK_ROOT ?? "";
const ADB = join(SDK, "platform-tools/adb");
/** Emulator console ports clear of 5554 and 5556, where a person's own emulators usually run. */
const CONSOLE = { a: 5584, b: 5586 } as const;
const NATIVE = join(ROOT, "demos/notes/native");
/** The bench's credential provider (`bench/passkeys/android`), which plays Google Password Manager. */
const PROVIDER = "dev.convex.embedded.passkeys";
const SERVICE = `${PROVIDER}/${PROVIDER}.Provider`;
/** The labels of the buttons that accept Credential Manager's create and get sheets. */
const ACCEPTS = ["Continue", "Create", "Sign in", "Use passkey"];
/** A hang guard on answering one sheet, in screen dumps (each about a second). */
const SHEET_TRIES = 90;

/** What an emulator's sign-in needs from the run beside its app. */
export interface Signer {
  /** The relay's URL on this host's loopback, which an emulator reaches through `adb reverse`. */
  relay: string;
  /** The local backend's URL on this host's loopback, reversed so upload URLs reach it. */
  backend?: string;
  /** Adds an Android app's origin to the deployment's `RP_ORIGINS`. */
  allow: (origin: string) => Promise<void>;
  builds: Builds;
}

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

  /** The Kotlin demo's bench build for device `name`, dialing `hop`: release's code plus the drill. */
  kotlin(name: string, hop: string): Promise<string> {
    return this.once(`kotlin-${name}`, async () => {
      const project = join(ROOT, "demos/notes/android");
      await exec("gradle", [
        "-p",
        project,
        "assembleBench",
        "-q",
        `-PdeploymentUrl=${hop}`,
        `-PapplicationIdSuffix=.p2p${name}`,
        `-PsigningKeyFile=${this.key}`,
      ]);
      return this.keep(join(project, "build/outputs/apk/bench"), `kotlin-${name}.apk`);
    });
  }

  /** The bench's credential provider, a debug build, so `run-as` reaches its passkey files. */
  passkeys(): Promise<string> {
    return this.once("passkeys", async () => {
      const project = join(ROOT, "packages/embedded/bench/passkeys/android");
      await exec("gradle", ["-p", project, "assembleDebug", "-q"]);
      return this.keep(join(project, "build/outputs/apk/debug"), "passkeys.apk");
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
  ios(hop: string, rpId: string): Promise<string> {
    return this.once("native-ios", async () => {
      const env = this.native(hop, { RP_ID: rpId, RP_MODE: "?mode=developer" });
      await this.prebuild("ios", env);
      await exec("pod", ["install"], { cwd: join(NATIVE, "ios"), env });
      const derived = join(this.target, "native-ios");
      await exec(
        "xcodebuild",
        [
          "-workspace",
          "ios/Embedded.xcworkspace",
          "-scheme",
          "Embedded",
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
          // Matches `APPLE_TEAM_ID` in `p2p.ts` so `application-identifier` passes AASA verification.
          "DEVELOPMENT_TEAM=U829M9DC6Z",
        ],
        { cwd: NATIVE, env },
      );
      return join(derived, "Build/Products/Release-iphonesimulator/Embedded.app");
    });
  }

  /**
   * What React Native's bundle bakes: the hop, no telemetry site, the pack's key, and the drill,
   * which only a build with `EXPO_PUBLIC_DRILL` carries (`demos/notes/native/metro.config.js`).
   */
  private native(hop: string, more: Record<string, string>): Record<string, string> {
    return {
      CI: "1",
      NODE_ENV: "production",
      EXPO_PUBLIC_CONVEX_URL: hop,
      EXPO_PUBLIC_CONVEX_SITE_URL: "",
      EXPO_PUBLIC_DRILL: "1",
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
  /** The passkey sheet: open from the provider's begin line until it logs the passkey made or used. */
  private sheet: "closed" | "open" = "closed";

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
      if (parts === null) return;
      const message = parts[2] ?? "";
      // The provider's line once it made this user's passkey, the event that it can be shared.
      if (message === `passkeys made ${this.user}`) void this.synced();
      // The provider's begin line is the event that the sheet is up, waiting for a person's tap.
      if (/^passkeys (register|list )/.test(message) && this.sheet === "closed") {
        this.sheet = "open";
        void this.answer();
      }
      if (/^passkeys (made|asserted) /.test(message)) this.sheet = "closed";
      this.lines.push({ at: Number(parts[1]) * 1000 - this.skew, message });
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
    signer: Signer,
  ): Promise<AndroidHost> {
    const relay = signer.relay;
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
      await AndroidHost.provide(serial, await signer.builds.passkeys(), user);
      await signer.allow(await AndroidHost.origin(apk));
      const bundle = (
        await exec(join(SDK, "build-tools", AndroidHost.tools(), "aapt2"), [
          "dump",
          "packagename",
          apk,
        ])
      ).trim();
      await adb("reverse", `tcp:${new URL(relay).port}`, `tcp:${new URL(relay).port}`);
      if (signer.backend !== undefined) {
        const cloud = new URL(signer.backend).port;
        await adb("reverse", `tcp:${cloud}`, `tcp:${cloud}`);
      }
      const skew = await AndroidHost.skew(serial);
      // The Kotlin host's socket marks: dialed, connected, sent before the first frame, framed.
      await adb("shell", "setprop", "log.tag.ConvexEmbedded", "D");
      await adb("logcat", "-c");
      const stream = spawn(
        ADB,
        [
          "-s",
          serial,
          "logcat",
          "-v",
          "epoch",
          "-s",
          `${drill.tag}:I`,
          "ConvexEmbedded:D",
          "BenchPasskeys:I",
        ],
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
   * Installs the bench's credential provider on `serial` and makes it the preferred service, as
   * Settings, Passwords, passkeys & accounts does: `credential_service` lists the enabled
   * providers and `credential_service_primary` the preferred one, which the sheet offers. The
   * user's passkey, where another device of theirs made it, goes into its files first, as a synced
   * password manager hands it to a second phone.
   */
  private static async provide(serial: string, apk: string, user: string): Promise<void> {
    const adb = (...args: string[]) => exec(ADB, ["-s", serial, ...args]);
    await adb("install", "-r", apk);
    await adb("shell", "settings", "put", "secure", "credential_service", SERVICE);
    await adb("shell", "settings", "put", "secure", "credential_service_primary", SERVICE);
    const held = join(PASSKEYS, `${user}.json`);
    if (!existsSync(held)) return;
    const staged = `/data/local/tmp/${user}.json`;
    await adb("push", held, staged);
    await adb("shell", "chmod", "644", staged);
    await adb(
      "shell",
      quoted(`run-as ${PROVIDER} sh -c 'mkdir -p files/passkeys && cp ${staged} files/passkeys/'`),
    );
  }

  /**
   * The origin an app's passkey ceremonies come from: `android:apk-key-hash:` and the base64url
   * SHA-256 of its signing certificate, as the provider writes it into the client data.
   */
  private static async origin(apk: string): Promise<string> {
    const printed = await exec(join(SDK, "build-tools", AndroidHost.tools(), "apksigner"), [
      "verify",
      "--print-certs",
      apk,
    ]);
    const digest = /certificate SHA-256 digest: ([0-9a-f]{64})/i.exec(printed)?.[1];
    if (digest === undefined) throw new Error(`no signing certificate in ${apk}`);
    return `android:apk-key-hash:${Buffer.from(digest, "hex").toString("base64url")}`;
  }

  /**
   * Answers Credential Manager's sheet as a person would, as the iOS UI test does
   * (`bench/passkeys/ios/UITests/Sheets.swift`): each tap follows a dump of the screen as it
   * stands, on the accepting button, else this user's entry. A tap while the sheet still slides in
   * is lost, so it is answered until the provider logs the passkey made or used, within a hang guard.
   */
  private async answer(): Promise<void> {
    const adb = (...args: string[]) => exec(ADB, ["-s", this.serial, ...args]);
    for (let attempt = 0; attempt < SHEET_TRIES && this.sheet === "open"; attempt++) {
      const dumped = await adb("exec-out", "uiautomator", "dump", "/dev/tty").catch(() => "");
      const nodes = [...dumped.matchAll(/<node [^>]*>/g)].map((match) => match[0]);
      const labelled = (label: string) => nodes.find((node) => node.includes(`text="${label}"`));
      const node = [...ACCEPTS, this.user].map(labelled).find((found) => found !== undefined);
      const bounds = /bounds="\[(\d+),(\d+)\]\[(\d+),(\d+)\]"/.exec(node ?? "");
      if (bounds === null || this.sheet !== "open") continue;
      const [x1, y1, x2, y2] = bounds.slice(1).map(Number);
      await adb("shell", "input", "tap", String((x1 + x2) / 2), String((y1 + y2) / 2)).catch(
        () => "",
      );
    }
  }

  /** Copies the passkey the provider just made for this host's user out, for their other devices. */
  private async synced(): Promise<void> {
    const made = await exec(ADB, [
      "-s",
      this.serial,
      "exec-out",
      "run-as",
      PROVIDER,
      "cat",
      `files/passkeys/${this.user}.json`,
    ]);
    mkdirSync(PASSKEYS, { recursive: true });
    writeFileSync(join(PASSKEYS, `${this.user}.json`), made);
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
