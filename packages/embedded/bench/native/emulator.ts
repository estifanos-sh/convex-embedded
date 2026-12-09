import { execFileSync, spawn, type ChildProcess } from "node:child_process";
import { openSync } from "node:fs";
import { join } from "node:path";

import { Log, type Logged } from "./log.ts";

/**
 * One Android emulator a run uses, and the process this run started for it, if any: only an
 * emulator the run started is stopped, by its pid. Every wait is an event: `adb wait-for-device`,
 * then the device's `sys.boot_completed` property, and the run ends when the app logs its last line.
 */
export class Emulator {
  readonly #adb: string;
  readonly serial: string;
  readonly #process: ChildProcess | undefined;

  private constructor(adb: string, serial: string, process: ChildProcess | undefined) {
    this.#adb = adb;
    this.serial = serial;
    this.#process = process;
  }

  /** A booted emulator: one already running, else the first AVD booted headless. */
  static open(sdk: string, log: string): Emulator {
    const adb = join(sdk, "platform-tools/adb");
    const running = Emulator.#serials(adb);
    if (running[0] !== undefined) return new Emulator(adb, running[0], undefined);
    const binary = join(sdk, "emulator/emulator");
    const avds = execFileSync(binary, ["-list-avds"], { encoding: "utf8" })
      .split("\n")
      .filter((line) => line.trim() !== "");
    if (avds[0] === undefined)
      throw new Error("no Android virtual device; create one with avdmanager");
    const output = openSync(log, "w");
    const child = spawn(
      binary,
      [
        "-avd",
        avds[0],
        "-no-window",
        "-no-audio",
        "-no-boot-anim",
        "-no-snapshot-save",
        "-gpu",
        "swiftshader_indirect",
      ],
      { stdio: ["ignore", output, output] },
    );
    let serials: string[];
    try {
      execFileSync(
        adb,
        [
          "wait-for-device",
          "shell",
          'while [ "$(getprop sys.boot_completed)" != "1" ]; do sleep 1; done',
        ],
        { stdio: "inherit" },
      );
      serials = Emulator.#serials(adb);
    } catch (error) {
      child.kill();
      throw error;
    }
    const emulator = new Emulator(adb, serials[0] ?? "", child);
    if (serials[0] === undefined) {
      emulator.close();
      throw new Error("the emulator booted but adb lists no emulator");
    }
    return emulator;
  }

  static boot(sdk: string, avd: string, port: number, log: string): Emulator {
    const adb = join(sdk, "platform-tools/adb");
    const serial = `emulator-${port}`;
    if (Emulator.#serials(adb).includes(serial)) return new Emulator(adb, serial, undefined);
    const output = openSync(log, "w");
    const child = spawn(
      join(sdk, "emulator/emulator"),
      [
        "-avd",
        avd,
        "-port",
        String(port),
        "-no-window",
        "-no-audio",
        "-no-boot-anim",
        "-no-snapshot-save",
        "-gpu",
        "host",
      ],
      { stdio: ["ignore", output, output] },
    );
    const emulator = new Emulator(adb, serial, child);
    try {
      execFileSync(
        adb,
        [
          "-s",
          serial,
          "wait-for-device",
          "shell",
          'while [ "$(getprop sys.boot_completed)" != "1" ]; do sleep 1; done',
        ],
        { stdio: "inherit" },
      );
    } catch (error) {
      emulator.close();
      throw error;
    }
    return emulator;
  }

  static #serials(adb: string): string[] {
    return execFileSync(adb, ["devices"], { encoding: "utf8" })
      .split("\n")
      .slice(1)
      .map((line) => line.trim().split(/\s+/))
      .filter((parts) => parts[1] === "device" && parts[0]?.startsWith("emulator-"))
      .map((parts) => parts[0] ?? "");
  }

  #adbRun(...args: string[]): void {
    execFileSync(this.#adb, ["-s", this.serial, ...args], { stdio: "inherit" });
  }

  /** Forward the device's `port` to the host's, so the app reaches a backend on the host's loopback. */
  reverse(port: number): void {
    this.#adbRun("reverse", `tcp:${port}`, `tcp:${port}`);
  }

  async diagnose(apk: string, bundle: string): Promise<Logged> {
    this.#adbRun("install", "-r", apk);
    // React Native writes a release build's `console.log` under `ReactNativeJS`.
    return this.logged(bundle, ".MainActivity", "ReactNativeJS");
  }

  /**
   * The marked lines the installed app `bundle` logs under `tag` from the launch of `activity` to
   * its `done`; the runtime logs a process's uncaught exception under `AndroidRuntime` before the
   * process dies.
   */
  async logged(bundle: string, activity: string, tag: string): Promise<Logged> {
    this.#adbRun("shell", "am", "force-stop", bundle);
    this.#adbRun("logcat", "-c");
    const stream = spawn(
      this.#adb,
      ["-s", this.serial, "logcat", "-v", "raw", `${tag}:I`, "AndroidRuntime:E", "*:S"],
      { stdio: ["ignore", "pipe", "inherit"] },
    );
    try {
      const logged = new Log(
        this.serial,
        (line) => line.trim(),
        (line) => line.includes("FATAL EXCEPTION"),
      ).read(stream);
      this.#adbRun("shell", "am", "start", "-W", "-n", `${bundle}/${activity}`);
      return await logged;
    } finally {
      stream.kill();
      try {
        this.#adbRun("shell", "am", "force-stop", bundle);
      } catch {}
    }
  }

  install(apk: string): void {
    this.#adbRun("install", "-r", apk);
  }

  reinstall(apk: string, bundle: string): void {
    try {
      this.#adbRun("uninstall", bundle);
    } catch {}
    this.#adbRun("install", apk);
  }

  async launch<T>(
    bundle: string,
    activity: string,
    tags: Record<string, "D" | "I">,
    read: (message: string, at: number) => T | undefined,
  ): Promise<T> {
    this.#adbRun("shell", "am", "force-stop", bundle);
    for (const [tag, level] of Object.entries(tags)) {
      if (level === "D") this.#adbRun("shell", "setprop", `log.tag.${tag}`, "DEBUG");
    }
    this.#adbRun("logcat", "-c");
    const filters = Object.entries(tags).map(([tag, level]) => `${tag}:${level}`);
    const stream = spawn(
      this.#adb,
      [
        "-s",
        this.serial,
        "logcat",
        "-v",
        "epoch",
        "-v",
        "usec",
        ...filters,
        "AndroidRuntime:E",
        "*:S",
      ],
      { stdio: ["ignore", "pipe", "inherit"] },
    );
    try {
      const found = new Log(
        this.serial,
        (line) => line,
        (line) => line.includes("FATAL EXCEPTION"),
      ).first(stream, (line) => {
        const parts = /^\s*(\d+\.\d+)\s+\d+\s+\d+\s+[VDIWEF]\s+[^:]*?:\s?(.*)$/.exec(line);
        return parts === null ? undefined : read(parts[2] ?? "", Number(parts[1]) * 1000);
      });
      this.#adbRun("shell", "am", "start", "-n", `${bundle}/${activity}`);
      return await found;
    } finally {
      stream.kill();
      try {
        this.#adbRun("shell", "am", "force-stop", bundle);
      } catch {}
    }
  }

  close(): void {
    this.#process?.kill();
  }
}
