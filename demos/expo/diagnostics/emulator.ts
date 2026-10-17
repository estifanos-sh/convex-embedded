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

  /** Install `apk`, launch it, and return what it logs until it is done. */
  async diagnose(apk: string, bundle: string): Promise<Logged> {
    this.#adbRun("install", "-r", apk);
    this.#adbRun("logcat", "-c");
    // React Native writes a release build's `console.log` under `ReactNativeJS`; the runtime logs a
    // process's uncaught exception under `AndroidRuntime` before the process dies.
    const stream = spawn(
      this.#adb,
      ["-s", this.serial, "logcat", "-v", "raw", "ReactNativeJS:I", "AndroidRuntime:E", "*:S"],
      { stdio: ["ignore", "pipe", "inherit"] },
    );
    try {
      const logged = new Log(
        this.serial,
        (line) => line.trim(),
        (line) => line.includes("FATAL EXCEPTION"),
      ).read(stream);
      this.#adbRun("shell", "am", "start", "-W", "-n", `${bundle}/.MainActivity`);
      return await logged;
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
