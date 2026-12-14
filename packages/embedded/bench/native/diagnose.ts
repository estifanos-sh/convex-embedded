// Runs the bench's field and file workloads (`text`, `items`, `page`, `files`) in a Release build of
// the notes demo's native app, bundled over the bench's application (`index.tsx` here, with
// CONVEX_EMBEDDED_DIAGNOSTICS=1) so it runs without Metro, on this checkout's own iOS simulator or
// an Android emulator, and writes each row with the app's memory to `target/bench/linear.<os>.json`.
// `--reconnect` instead runs the reconnect check (`reconnect.ts`) against a private local backend
// the bench's application is deployed to, and writes its steps to `target/bench/reconnect.<os>.json`;
// `--ab` runs the A/B harness (`../ab`, `EMBEDDED_AB_ROUNDS` rounds) and writes `target/bench/ab.<os>.json`.
// `--hosts` builds the bench's application into the React Native diagnostics app and into the
// native host's own (the Swift probe, `packages/embedded/bench/native/Probe`, on iOS; `kotlin/` here on
// Android), runs the same workloads with the same seed (`hosts.ts`) in each, the two apps launched
// in turn for `EMBEDDED_HOSTS_ROUNDS` rounds, and prints one table of what each operation crossed
// and spent per host, written to `target/bench/hosts.<os>.json`.
// `--launch` times the notes demo's launch to its first deployment answer and its parts (the
// libraries' debug-level `launch` marks), fresh and relaunched, interleaved with the build
// `EMBEDDED_LAUNCH_BASE` names, and writes `target/bench/launch.<os>.json`.
//
//   node packages/embedded/bench/native/diagnose.ts <ios|android> [--reconnect|--ab|--launch|--hosts]
import { execFileSync } from "node:child_process";
import { createHash } from "node:crypto";
import { existsSync, mkdirSync, readFileSync, readdirSync, rmSync, writeFileSync } from "node:fs";
import { homedir, tmpdir } from "node:os";
import { basename, join, relative, resolve, sep } from "node:path";

import { Backend } from "../../../../tools/backend.ts";
import { signingKey } from "../benchkey.ts";
import { Emulator } from "./emulator.ts";
import { Table } from "../ab/table.ts";
import type { Paired } from "../ab/pairs.ts";
import { Lock } from "./lock.ts";
import type { Logged } from "./log.ts";
import { Simulator } from "./simulator.ts";

const BUNDLE = "dev.convex.embedded.demo";
const NDK = "28.1.13356709";
const JDK = 17;
const SIZES = [
  "EMBEDDED_LINEAR_KEYSTROKES",
  "EMBEDDED_LINEAR_ITEMS",
  "EMBEDDED_LINEAR_FILE_BYTES",
  "EMBEDDED_LINEAR_FILE_READS",
  "EMBEDDED_LINEAR_PAGES",
];

const [platform, ...flags] = process.argv.slice(2);
if (
  (platform !== "ios" && platform !== "android") ||
  flags.some(
    (flag) =>
      flag !== "--reconnect" && flag !== "--ab" && flag !== "--launch" && flag !== "--hosts",
  ) ||
  flags.length > 1
) {
  throw new Error(
    "usage: node packages/embedded/bench/native/diagnose.ts <ios|android> [--reconnect|--ab|--launch|--hosts]",
  );
}
const reconnect = flags.includes("--reconnect");
const ab = flags.includes("--ab");
const launching = flags.includes("--launch");
const root = resolve(import.meta.dirname, "../../../..");
const expo = join(root, "demos/notes/native");
const entry = join(import.meta.dirname, "index.tsx");
// Names this checkout among the lanes sharing the machine, as the simulator and its lock do.
const key = createHash("sha256").update(`${root}${sep}`).digest("hex").slice(0, 16);
const outside = join(tmpdir(), "convex-embedded", key);

const dotenv = (() => {
  const values: Record<string, string> = {};
  const path = join(root, ".env.local");
  if (!existsSync(path)) return values;
  for (const raw of readFileSync(path, "utf8").split("\n")) {
    const line = raw.trim().replace(/^export /, "");
    const at = line.indexOf("=");
    if (line === "" || line.startsWith("#") || at < 0) continue;
    const value = line.slice(at + 1).trim();
    values[line.slice(0, at).trim()] = /^["']/.test(value)
      ? value.slice(1, value.lastIndexOf(value[0] ?? ""))
      : (value.split(" #")[0] ?? "").trim();
  }
  return values;
})();
const value = (name: string): string | undefined =>
  process.env[name]?.trim() || dotenv[name]?.trim() || undefined;

const run = (
  command: string,
  args: string[],
  options: { cwd?: string; env?: Record<string, string> } = {},
): void => {
  execFileSync(command, args, {
    stdio: "inherit",
    cwd: options.cwd,
    env: { ...process.env, ...options.env },
  });
};
const vp = join(root, "node_modules/.bin/vp");

// Expo's deployment, unless the environment already sets it: the checkout's `.env.local` URL.
const deployment: Record<string, string> = process.env.EXPO_PUBLIC_CONVEX_URL?.trim()
  ? {}
  : Object.fromEntries(
      [value("VITE_CONVEX_URL") ?? value("CONVEX_URL")]
        .filter((url) => url !== undefined)
        .map((url) => ["EXPO_PUBLIC_CONVEX_URL", url]),
    );
// The bench's workload sizes, as the public variables the bundle inlines.
const sizes = Object.fromEntries(
  SIZES.flatMap((name) => {
    const size = process.env[name]?.trim();
    return size ? [[`EXPO_PUBLIC_${name}`, size]] : [];
  }),
);

const prepare = (): void => {
  run(vp, ["run", "build:ts"], { cwd: join(root, "packages/embedded") });
  run("node", [join(root, "tools/build.ts"), "mobile", platform, "--prepare"], {
    cwd: root,
    env: { CONVEX_EMBEDDED_DIAGNOSTICS: "1" },
  });
  run(vp, ["exec", "expo", "prebuild", "--platform", platform, "--no-install"], {
    cwd: expo,
    env: deployment,
  });
};

/**
 * An ad hoc signature, which embeds the app's simulated entitlements: unsigned, a simulator app's
 * store open is refused by the Keychain (`errSecMissingEntitlement`).
 */
const SIMULATOR_SIGNING = ["CODE_SIGN_IDENTITY=-", "CODE_SIGN_STYLE=Manual", "DEVELOPMENT_TEAM="];

const ios = (bench: Record<string, string>): string => {
  prepare();
  const project = join(expo, "ios");
  const diagnostics = { CONVEX_EMBEDDED_DIAGNOSTICS: "1" };
  run("pod", ["install"], { cwd: project, env: diagnostics });
  const workspace = readdirSync(project).find((name) => name.endsWith(".xcworkspace"));
  if (workspace === undefined) throw new Error(`expo prebuild left no workspace in ${project}`);
  const scheme = basename(workspace, ".xcworkspace");
  const derived = join(outside, "expo/ios-diagnostics");
  run(
    "xcodebuild",
    [
      "-workspace",
      workspace,
      "-scheme",
      scheme,
      "-configuration",
      "Release",
      "-sdk",
      "iphonesimulator",
      "-destination",
      "generic/platform=iOS Simulator",
      "-derivedDataPath",
      derived,
      // Signed ad hoc, so the simulator build carries the entitlements its Keychain slots need.
      ...SIMULATOR_SIGNING,
      "build",
    ],
    {
      cwd: project,
      env: {
        ...diagnostics,
        ENTRY_FILE: entry,
        ...sizes,
        ...bench,
      },
    },
  );
  return join(derived, "Build/Products/Release-iphonesimulator", `${scheme}.app`);
};

/** The SDK holding the pinned NDK, else one with command-line tools, else any. */
const sdk = (): string => {
  const configured = value("ANDROID_HOME") ?? value("ANDROID_SDK_ROOT");
  const candidates = [
    ...(configured ? [configured] : []),
    join(homedir(), "Library/Android/sdk"),
    join(homedir(), "Android/Sdk"),
    "/opt/homebrew/share/android-commandlinetools",
    "/usr/local/share/android-commandlinetools",
  ];
  const found =
    candidates.find((path) => existsSync(join(path, "ndk", NDK, "source.properties"))) ??
    candidates.find((path) => existsSync(join(path, "cmdline-tools"))) ??
    candidates.find((path) => existsSync(path));
  if (found === undefined) throw new Error("no Android SDK; set ANDROID_HOME");
  return found;
};

/** `JAVA_HOME` of a JDK `JDK`: Gradle refuses a JDK newer than it knows. */
const java = (): Record<string, string> => {
  const candidates = [
    ...(process.env.JAVA_HOME ? [process.env.JAVA_HOME] : []),
    ...(process.platform === "darwin"
      ? [
          (() => {
            try {
              return execFileSync("/usr/libexec/java_home", ["-v", String(JDK)], {
                encoding: "utf8",
              }).trim();
            } catch {
              return "";
            }
          })(),
        ]
      : []),
    "/opt/homebrew/opt/openjdk@17/libexec/openjdk.jdk/Contents/Home",
    "/usr/local/opt/openjdk@17/libexec/openjdk.jdk/Contents/Home",
  ];
  const home = candidates.find((path) => {
    try {
      const release = readFileSync(join(path, "release"), "utf8");
      return Number(/^JAVA_VERSION="(?:1\.)?(\d+)/m.exec(release)?.[1]) === JDK;
    } catch {
      return false;
    }
  });
  return home === undefined
    ? {}
    : { JAVA_HOME: home, PATH: `${join(home, "bin")}:${process.env.PATH ?? ""}` };
};

/** React Native's Gradle plugin bundles `ENTRY_FILE`, relative to the app; one ABI is built. */
const android = (android: string, bench: Record<string, string>): string => {
  prepare();
  const project = join(expo, "android");
  // A Release build refuses cleartext traffic, and the reconnect check's private backend is
  // `http://127.0.0.1` through `adb reverse`; only that build may speak it.
  const manifest = join(project, "app/src/main/AndroidManifest.xml");
  const cleartext = ' android:usesCleartextTraffic="true"';
  const declared = readFileSync(manifest, "utf8").replace(cleartext, "");
  writeFileSync(
    manifest,
    reconnect ? declared.replace("<application", `<application${cleartext}`) : declared,
  );
  run(
    join(project, "gradlew"),
    ["assembleRelease", "--no-daemon", "-PreactNativeArchitectures=arm64-v8a"],
    {
      cwd: project,
      env: {
        ...java(),
        ...deployment,
        ANDROID_HOME: android,
        CONVEX_EMBEDDED_DIAGNOSTICS: "1",
        ENTRY_FILE: relative(expo, entry),
        ...sizes,
        ...bench,
      },
    },
  );
  return join(project, "app/build/outputs/apk/release/app-release.apk");
};

/**
 * Deploy the application at `functions` to `backend` from a throwaway project in the package's
 * build cache, whose `convex.json` names them.
 */
const deploy = (backend: Backend, functions: string): void => {
  const package_ = join(root, "packages/embedded");
  const project = join(package_, "node_modules/.cache/expo-reconnect-app");
  rmSync(project, { recursive: true, force: true });
  mkdirSync(project, { recursive: true });
  writeFileSync(
    join(project, "package.json"),
    JSON.stringify({ private: true, dependencies: { convex: "*" } }),
  );
  writeFileSync(
    join(project, "convex.json"),
    JSON.stringify({ functions: relative(project, functions) }),
  );
  try {
    run(
      join(package_, "node_modules/.bin/convex"),
      ["dev", "--once", "--typecheck", "disable", "--codegen", "disable"],
      { cwd: project, env: backend.env },
    );
  } finally {
    rmSync(project, { recursive: true, force: true });
  }
};

const device = async (bench: Record<string, string>, port?: number): Promise<Logged> => {
  mkdirSync(outside, { recursive: true });
  if (platform === "android") {
    const home = sdk();
    const apk = android(home, bench);
    // Every checkout shares the machine's one emulator and installs the same bundle on it.
    const lock = await Lock.hold("emulator", "emulator", "diagnose");
    try {
      const emulator = Emulator.open(home, join(outside, "emulator.log"));
      try {
        if (port !== undefined) emulator.reverse(port);
        return await emulator.diagnose(apk, BUNDLE);
      } finally {
        emulator.close();
      }
    } finally {
      lock.release();
    }
  }
  const app = ios(bench);
  const simulator = await Simulator.open(
    `convex-embedded ${basename(root)} ${key.slice(0, 8)}`,
    key,
    "diagnose",
  );
  try {
    return await simulator.diagnose(app, BUNDLE);
  } finally {
    simulator.close();
  }
};

const mib = (bytes: unknown): string =>
  typeof bytes === "number" ? `${(bytes / 2 ** 20).toFixed(1)} MiB` : "?";

const measure = async (): Promise<Logged> => {
  if (ab)
    return device({
      EXPO_PUBLIC_EMBEDDED_AB: "1",
      ...(process.env.EMBEDDED_AB_ROUNDS
        ? { EXPO_PUBLIC_EMBEDDED_AB_ROUNDS: process.env.EMBEDDED_AB_ROUNDS }
        : {}),
    });
  if (!reconnect) return device({});
  const backend = await Backend.open(
    `expo-reconnect-${process.pid}`,
    join(root, "packages/embedded/node_modules/.bin/convex"),
    join(root, "packages/embedded"),
  );
  // The backend is a process of its own, which a signal ending this one would leave running.
  for (const signal of ["SIGINT", "SIGTERM"] as const) {
    process.once(signal, () => void backend.close().finally(() => process.exit(130)));
  }
  try {
    deploy(backend, join(root, "packages/embedded/bench/linear/convex"));
    // A simulator reaches the host's loopback; an emulator's is its own, so its port is reversed.
    return await device(
      { EXPO_PUBLIC_EMBEDDED_BENCH_URL: backend.url },
      Number(new URL(backend.url).port),
    );
  } finally {
    await backend.close();
  }
};

const DEMO = "dev.convex.embedded.notes";
const IOS_DEMO = "TrestleInc.Embedded";
// Fixed, so a build kept from an earlier run reaches the backend this run starts.
const LAUNCH_PORTS = [3301, 3302] as const;

const swiftDemo = (url: string): string => {
  run("node", [join(root, "tools/build.ts"), "mobile", "ios"], { cwd: root });
  const derived = join(outside, "swift-launch");
  run(
    "xcodebuild",
    [
      "-project",
      join(root, "demos/notes/swift/Notes.xcodeproj"),
      "-scheme",
      "Embedded",
      "-configuration",
      "Release",
      "-sdk",
      "iphonesimulator",
      "-destination",
      "generic/platform=iOS Simulator",
      "-derivedDataPath",
      derived,
      "ARCHS=arm64",
      "CODE_SIGNING_ALLOWED=NO",
      "build",
    ],
    { cwd: root },
  );
  const app = join(derived, "Build/Products/Release-iphonesimulator/Embedded.app");
  writeFileSync(join(app, "deployment.txt"), url);
  return app;
};

const kotlinDemo = (home: string, url: string): string => {
  const env = { ...java(), ANDROID_HOME: home };
  run("node", [join(root, "tools/build.ts"), "mobile", "android"], { cwd: root, env });
  const project = join(root, "demos/notes/android");
  run("gradle", ["-p", project, "assembleRelease", `-PdeploymentUrl=${url}`], { env });
  const outputs = join(project, "build/outputs/apk/release");
  const apk = readdirSync(outputs).find((name) => name.endsWith(".apk"));
  if (apk === undefined) throw new Error(`the Kotlin demo's build left no APK in ${outputs}`);
  return join(outputs, apk);
};

const MARKS = ["open", "opened", "mapped", "installed", "connect", "connected", "frame"] as const;
type Mark = (typeof MARKS)[number];
type Launched = Record<"list" | "online" | Mark, number>;

/** Each line's time, from the demo's launch: the list's line logs it as many ms after that. */
class Marks {
  readonly #at = new Map<string, number>();
  #list: number | undefined;
  #online: number | undefined;

  read(message: string, at: number): Launched | undefined {
    const span = /perf (list|online) ([\d.]+) ms/.exec(message);
    if (span?.[1] === "list" && this.#list === undefined) {
      this.#list = Number(span[2]);
      this.#at.set("list", at);
    }
    if (span?.[1] === "online") this.#online ??= Number(span[2]);
    const mark = /^launch (\w+)$/.exec(message)?.[1];
    if (mark !== undefined && !this.#at.has(mark)) this.#at.set(mark, at);
    const listed = this.#at.get("list");
    if (
      this.#list === undefined ||
      this.#online === undefined ||
      listed === undefined ||
      MARKS.some((name) => !this.#at.has(name))
    )
      return undefined;
    const launched = listed - this.#list;
    const since = (name: Mark): number =>
      Math.round(((this.#at.get(name) ?? 0) - launched) * 100) / 100;
    return {
      list: this.#list,
      online: this.#online,
      open: since("open"),
      opened: since("opened"),
      mapped: since("mapped"),
      installed: since("installed"),
      connect: since("connect"),
      connected: since("connected"),
      frame: since("frame"),
    };
  }
}

/** Each part of a launch to its first answer, in ms; the pack is mapped beside the store's open. */
const PARTS = [
  "before open",
  "store open",
  "pack map",
  "install",
  "dial after install",
  "handshake",
  "first frame after open",
  "online after first frame",
  "list after online",
] as const;

const parts = (launched: Launched): Record<(typeof PARTS)[number], number> => ({
  "before open": launched.open,
  "store open": launched.opened - launched.open,
  "pack map": launched.mapped - launched.open,
  install: launched.installed - Math.max(launched.opened, launched.mapped),
  "dial after install": launched.connect - launched.installed,
  handshake: launched.connected - launched.connect,
  "first frame after open": launched.frame - launched.connected,
  "online after first frame": launched.online - launched.frame,
  "list after online": launched.list - launched.online,
});

const median = (values: number[]): number => {
  const sorted = [...values].sort((a, b) => a - b);
  const middle = sorted.length >> 1;
  return sorted.length % 2 === 1
    ? (sorted[middle] ?? 0)
    : ((sorted[middle - 1] ?? 0) + (sorted[middle] ?? 0)) / 2;
};

const avd = (): string => {
  const name = process.env.EMBEDDED_LAUNCH_AVD?.trim();
  if (!name) throw new Error("--launch on Android boots the AVD EMBEDDED_LAUNCH_AVD names");
  return name;
};

const launches = async (): Promise<void> => {
  const rounds = Number(process.env.EMBEDDED_LAUNCH_ROUNDS ?? 10);
  const base = process.env.EMBEDDED_LAUNCH_BASE?.trim() || undefined;
  mkdirSync(outside, { recursive: true });
  run(vp, ["run", "build:ts"], { cwd: join(root, "packages/embedded") });
  for (const artifact of ["icu", "packer"])
    run("node", [join(root, "tools/build.ts"), artifact], { cwd: root });
  const backend = await Backend.open(
    `launch-${process.pid}`,
    join(root, "packages/embedded/node_modules/.bin/convex"),
    join(root, "packages/embedded"),
    LAUNCH_PORTS,
  );
  for (const signal of ["SIGINT", "SIGTERM"] as const) {
    process.once(signal, () => void backend.close().finally(() => process.exit(130)));
  }
  try {
    deploy(backend, join(root, "demos/notes/convex"));
    const home = platform === "android" ? sdk() : "";
    const built = platform === "ios" ? swiftDemo(backend.url) : kotlinDemo(home, backend.url);
    const kept = join(root, "target/bench/launch", basename(built));
    rmSync(kept, { recursive: true, force: true });
    mkdirSync(join(root, "target/bench/launch"), { recursive: true });
    run("cp", ["-R", built, kept]);
    const variants: Array<[string, string]> =
      base === undefined
        ? [["lane", kept]]
        : [
            ["base", base],
            ["lane", kept],
          ];
    const device =
      platform === "ios"
        ? await Simulator.open(
            `convex-embedded ${basename(root)} ${key.slice(0, 8)}`,
            key,
            "launch",
          )
        : Emulator.boot(home, avd(), 5600, join(outside, "emulator.log"));
    const samples: Record<string, { fresh: Launched[]; relaunched: Launched[] }> = {};
    try {
      const install = (app: string): void =>
        device instanceof Simulator ? device.reinstall(app, IOS_DEMO) : device.reinstall(app, DEMO);
      const launch = (): Promise<Launched> => {
        const marks = new Marks();
        return device instanceof Simulator
          ? device.launch(
              IOS_DEMO,
              '(subsystem == "dev.convex.embedded.notes" AND category == "perf") OR (subsystem == "dev.convex.embedded" AND category == "launch")',
              (message, at) => marks.read(message, at),
            )
          : device.launch(
              DEMO,
              ".NotesActivity",
              { perf: "I", ConvexEmbedded: "D" },
              (message, at) => marks.read(message, at),
            );
      };
      install(kept);
      await launch();
      for (let round = 0; round < rounds; round++) {
        for (const [name, app] of round % 2 === 0 ? variants : [...variants].reverse()) {
          install(app);
          const fresh = await launch();
          const relaunched = await launch();
          const held = (samples[name] ??= { fresh: [], relaunched: [] });
          held.fresh.push(fresh);
          held.relaunched.push(relaunched);
          console.log(
            `round ${round} ${name}: fresh list ${fresh.list} online ${fresh.online}; relaunched list ${relaunched.list} online ${relaunched.online} ms`,
          );
        }
      }
    } finally {
      device.close();
    }
    const summary = Object.fromEntries(
      Object.entries(samples).map(([name, { fresh, relaunched }]) => [
        name,
        Object.fromEntries(
          (
            [
              ["fresh", fresh],
              ["relaunched", relaunched],
            ] as const
          ).flatMap(([kind, list]) =>
            ["list", "online", ...PARTS].map((span) => {
              const values = list.map(
                (launched) =>
                  ({ list: launched.list, online: launched.online, ...parts(launched) })[span] ?? 0,
              );
              return [
                `${kind} ${span}`,
                { median: median(values), min: Math.min(...values), max: Math.max(...values) },
              ];
            }),
          ),
        ),
      ]),
    );
    const report = join(root, `target/bench/launch.${platform}.json`);
    writeFileSync(report, JSON.stringify({ platform, rounds, samples, summary }, null, 2));
    console.table(
      Object.fromEntries(
        Object.entries(summary).flatMap(([name, spans]) =>
          Object.entries(spans).map(([span, { median, min, max }]) => [
            `${name} ${span}`,
            { median: median.toFixed(1), min: min.toFixed(1), max: max.toFixed(1) },
          ]),
        ),
      ),
    );
    console.log(report);
  } finally {
    await backend.close();
  }
};

const PROBE = "dev.convex.embedded.probe.embedded";
const KOTLIN = "dev.convex.embedded.bench";
/** The per-operation columns of the hosts table, each a counted total divided by the operations. */
const COLUMNS = [
  "calls",
  "gives",
  "turns",
  "bytesIn",
  "bytesOut",
  "coreUs",
  "threadUs",
  "otherUs",
  "medianUs",
] as const;
type Column = (typeof COLUMNS)[number];

/** The Swift probe built over the bench's application. */
const swiftHost = (signing: string): string => {
  const derived = join(outside, "swift-hosts");
  run(
    "xcodebuild",
    [
      "-project",
      join(root, "packages/embedded/bench/native/Probe/ProbeEmbedded.xcodeproj"),
      "-scheme",
      "ProbeEmbedded",
      "-configuration",
      "Release",
      "-sdk",
      "iphonesimulator",
      "-destination",
      "generic/platform=iOS Simulator",
      "-derivedDataPath",
      derived,
      "ARCHS=arm64",
      ...SIMULATOR_SIGNING,
      "build",
    ],
    {
      cwd: root,
      env: { PROBE_APP: "bench", CONVEX_EMBEDDED_SIGNING_KEY_FILE: signing },
    },
  );
  return join(derived, "Build/Products/Release-iphonesimulator/ProbeEmbedded.app");
};

/** The Kotlin bench app (`kotlin/`), over the library the React Native build just built. */
const kotlinHost = (home: string, signing: string): string => {
  const project = join(import.meta.dirname, "kotlin");
  run("gradle", ["-p", project, "assembleRelease", "--no-daemon", `-PsigningKeyFile=${signing}`], {
    env: { ...java(), ANDROID_HOME: home },
  });
  return join(project, "build/outputs/apk/release/hosts-release.apk");
};

const hosts = async (): Promise<void> => {
  const rounds = Number(process.env.EMBEDDED_HOSTS_ROUNDS ?? 10);
  mkdirSync(outside, { recursive: true });
  const home = platform === "android" ? sdk() : "";
  // The bench's application seals fields, so every host's pack is signed with the bench's key.
  const signing = join(outside, "benchkey.pem");
  writeFileSync(signing, signingKey);
  const bench = { EXPO_PUBLIC_EMBEDDED_HOSTS: "1", CONVEX_EMBEDDED_SIGNING_KEY_FILE: signing };
  const rn = platform === "ios" ? ios(bench) : android(home, bench);
  const own = platform === "ios" ? swiftHost(signing) : kotlinHost(home, signing);
  const device =
    platform === "ios"
      ? await Simulator.open(`convex-embedded ${basename(root)} ${key.slice(0, 8)}`, key, "hosts")
      : Emulator.boot(home, avd(), 5620, join(outside, "emulator.log"));
  const rows: Array<Record<string, unknown>> = [];
  const errors: string[] = [];
  try {
    const launches: Array<[string, () => Promise<Logged>]> =
      device instanceof Simulator
        ? (() => {
            device.reinstall(rn, BUNDLE);
            device.reinstall(own, PROBE);
            return [
              [`rn-ios`, () => device.logged(BUNDLE)],
              ["swift", () => device.logged(PROBE, ["-step", "hosts"])],
            ];
          })()
        : (() => {
            device.install(rn);
            device.install(own);
            return [
              ["rn-android", () => device.logged(BUNDLE, ".MainActivity", "ReactNativeJS")],
              ["kotlin", () => device.logged(KOTLIN, ".Hosts", "ConvexEmbeddedBench")],
            ];
          })();
    for (let round = 0; round < rounds; round++) {
      for (const [name, launch] of round % 2 === 0 ? launches : [...launches].reverse()) {
        const logged = await launch();
        for (const row of logged.rows) if (row.hosts === true) rows.push({ ...row, round });
        errors.push(...logged.errors.map((error) => `${name} round ${round}: ${error}`));
        console.log(
          `round ${round} ${name}: ${logged.rows.length} lines, ${logged.errors.length} errors`,
        );
      }
    }
  } finally {
    device.close();
  }
  const report = join(root, `target/bench/hosts.${platform}.json`);
  mkdirSync(join(root, "target/bench"), { recursive: true });
  writeFileSync(report, JSON.stringify({ platform, rounds, rows, errors }, null, 2));
  const per = (row: Record<string, unknown>, column: Column): number => {
    const ops = Number(row.ops);
    const ns = (field: string) => Number(row[field] ?? 0) / 1000 / ops;
    if (column === "medianUs") return Number(row.medianUs);
    if (column === "coreUs") return ns("coreNs");
    if (column === "threadUs") return ns("threadNs");
    if (column === "otherUs") return ns("processNs") - ns("coreNs") - ns("threadNs");
    return Number(row[column] ?? 0) / ops;
  };
  const wall = platform === "ios" ? "simulator" : "emulator";
  const table: Record<string, Record<string, string>> = {};
  for (const workload of ["open", "keystroke", "watched", "append", "page"]) {
    const names = [...new Set(rows.map((row) => String(row.host)))].sort((a, b) =>
      a.startsWith("rn") === b.startsWith("rn") ? 0 : a.startsWith("rn") ? -1 : 1,
    );
    const medians = names.map((name) => {
      const own = rows.filter((row) => row.host === name && row.workload === workload);
      return {
        name,
        columns: Object.fromEntries(
          COLUMNS.map((column) => [column, median(own.map((row) => per(row, column)))]),
        ),
        peak: median(own.map((row) => Number(Object(row.memory).peak ?? 0))),
      };
    });
    for (const { name, columns, peak } of medians)
      table[`${workload} ${name}`] = {
        ...Object.fromEntries(
          COLUMNS.map((column) => [
            column === "medianUs" ? `${wall} µs` : column,
            (columns[column] ?? 0).toFixed(column.endsWith("Us") ? 1 : 2),
          ]),
        ),
        "peak MiB": mib(peak).replace(" MiB", ""),
      };
    const [a, b] = medians;
    if (a !== undefined && b !== undefined)
      table[`${workload} ${a.name}/${b.name}`] = Object.fromEntries(
        COLUMNS.map((column) => {
          const over = b.columns[column] ?? 0;
          return [
            column === "medianUs" ? `${wall} µs` : column,
            over === 0 ? "-" : `${((a.columns[column] ?? 0) / over).toFixed(2)}x`,
          ];
        }),
      );
  }
  console.log(
    `per operation, medians over ${rounds} rounds; µs columns: coreUs the cores' threads' CPU, threadUs the JavaScript or main thread's CPU, otherUs the rest of the process's CPU; ${wall} µs is ${wall} wall time, not a device's`,
  );
  console.table(table);
  console.log(report);
  if (errors.length > 0) throw new Error(`the hosts run failed:\n${errors.join("\n")}`);
};

if (launching) {
  await launches();
  process.exit(0);
}

if (flags.includes("--hosts")) {
  await hosts();
  process.exit(0);
}

const { rows, errors, steps } = await measure();
if (ab) {
  const report = join(root, `target/bench/ab.${platform}.json`);
  mkdirSync(join(root, "target/bench"), { recursive: true });
  const paired = rows.filter((row) => row.ab === true) as unknown as Paired[];
  writeFileSync(report, JSON.stringify({ host: platform, rows: paired }, null, 2));
  for (const row of paired) console.log(Table.line(row));
  console.log(report);
  if (errors.length > 0) throw new Error(`the A/B run failed:\n${errors.join("\n")}`);
} else if (reconnect) {
  const report = join(root, `target/bench/reconnect.${platform}.json`);
  mkdirSync(join(root, "target/bench"), { recursive: true });
  writeFileSync(report, JSON.stringify({ platform, steps, errors }, null, 2));
  console.log(report);
  if (errors.length > 0) throw new Error(`the reconnect check failed:\n${errors.join("\n")}`);
} else {
  const report = join(root, `target/bench/linear.${platform}.json`);
  mkdirSync(join(root, "target/bench"), { recursive: true });
  writeFileSync(report, JSON.stringify({ browser: platform, rows }, null, 2));
  console.table(
    rows.map((row) => {
      const per = row.perOp as { median?: number } | undefined;
      const memory = (row.memory as { device?: { current?: number; peak?: number } } | undefined)
        ?.device;
      return {
        scale: row.scale,
        workload: row.workload,
        phase: row.phase,
        ms: Number(row.ms).toFixed(1),
        "µs/op": per?.median === undefined ? "" : per.median.toFixed(0),
        memory: memory === undefined ? "" : `${mib(memory.current)} / peak ${mib(memory.peak)}`,
      };
    }),
  );
  console.log(report);
  if (rows.length === 0) throw new Error("the diagnostics run logged no rows");
  if (errors.length > 0) throw new Error(`the diagnostics run failed:\n${errors.join("\n")}`);
}
