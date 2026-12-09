import { execFileSync, spawn } from "node:child_process";

import { Lock } from "./lock.ts";
import { Log, type Logged } from "./log.ts";

interface Device {
  name?: string;
  udid?: string;
  state?: string;
  deviceTypeIdentifier?: string;
}

const ndjson = (line: string): string | undefined => {
  try {
    const event = JSON.parse(line);
    return typeof event?.eventMessage === "string" ? event.eventMessage : undefined;
  } catch {
    return undefined;
  }
};

const stamped = (line: string): { message: string; at: number } | undefined => {
  try {
    const event = JSON.parse(line);
    const parts = /^(\S+) (\S+?)\.(\d+)([+-]\d\d)(\d\d)$/.exec(event?.timestamp ?? "");
    if (typeof event?.eventMessage !== "string" || parts === null) return undefined;
    const [, day, time, fraction, hours, minutes] = parts;
    const at = Date.parse(`${day}T${time}${hours}:${minutes}`) + Number(`0.${fraction}`) * 1000;
    return { message: event.eventMessage, at };
  } catch {
    return undefined;
  }
};

const simctl = (...args: string[]): string =>
  execFileSync("xcrun", ["simctl", ...args], {
    encoding: "utf8",
    stdio: ["ignore", "pipe", "inherit"],
  });

/**
 * The iOS simulator a checkout runs its app on, held for as long as a run uses it.
 *
 * Each checkout has a simulator of its own, named for its workspace key and created the first time
 * it is wanted: every lane's app is the same bundle, so a lane installing it on a simulator another
 * lane runs replaces that lane's app mid-run. A run holds its checkout's simulator's lock (`Lock`,
 * `simulator-<key>`), so two runs of one checkout take turns and a waiter is told who holds it. A run shuts the simulator down after it when it booted it.
 */
export class Simulator {
  readonly udid: string;
  readonly name: string;
  readonly #booted: boolean;
  readonly #lock: Lock;

  private constructor(udid: string, name: string, booted: boolean, lock: Lock) {
    this.udid = udid;
    this.name = name;
    this.#booted = booted;
    this.#lock = lock;
  }

  static async open(name: string, key: string, what: string): Promise<Simulator> {
    const lock = await Lock.hold(`simulator-${key}`, name, what);
    let simulator: Simulator;
    try {
      const [udid, booted] = Simulator.#find(name);
      simulator = new Simulator(udid, name, booted, lock);
    } catch (error) {
      lock.release();
      throw error;
    }
    try {
      if (simulator.#booted) simctl("boot", simulator.udid);
      simctl("bootstatus", simulator.udid);
    } catch (error) {
      simulator.close();
      throw error;
    }
    return simulator;
  }

  /** The udid of the simulator named `name` and whether it needs booting; created when absent. */
  static #find(name: string): [string, boolean] {
    const listed: { devices?: Record<string, Device[]> } = JSON.parse(
      simctl("list", "devices", "available", "-j"),
    );
    const devices = Object.entries(listed.devices ?? {}).flatMap(([runtime, list]) =>
      list.map((device) => ({ runtime, device })),
    );
    const own = devices.find(({ device }) => device.name === name);
    if (own?.device.udid !== undefined) return [own.device.udid, own.device.state !== "Booted"];
    const template = devices.find(
      ({ device }) => device.name?.startsWith("iPhone") && device.deviceTypeIdentifier,
    );
    if (template?.device.deviceTypeIdentifier === undefined) {
      throw new Error("no available iPhone simulator to copy; add one in Xcode");
    }
    const kind = template.device.deviceTypeIdentifier;
    return [simctl("create", name, kind, template.runtime).trim(), true];
  }

  async diagnose(app: string, bundle: string): Promise<Logged> {
    simctl("install", this.udid, app);
    return this.logged(bundle);
  }

  /** The marked lines the installed app `bundle` logs from its launch with `args` to its `done`. */
  async logged(bundle: string, args: string[] = []): Promise<Logged> {
    const stream = spawn(
      "xcrun",
      [
        "simctl",
        "spawn",
        this.udid,
        "log",
        "stream",
        "--style",
        "ndjson",
        "--level",
        "debug",
        "--predicate",
        'eventMessage CONTAINS "convex-embedded-diagnostics"',
      ],
      { stdio: ["ignore", "pipe", "inherit"] },
    );
    try {
      const logged = new Log(this.name, ndjson).read(stream);
      simctl("launch", "--terminate-running-process", this.udid, bundle, ...args);
      return await logged;
    } finally {
      stream.kill();
      try {
        simctl("terminate", this.udid, bundle);
      } catch {}
    }
  }

  reinstall(app: string, bundle: string): void {
    try {
      simctl("uninstall", this.udid, bundle);
    } catch {}
    simctl("install", this.udid, app);
  }

  async launch<T>(
    bundle: string,
    predicate: string,
    read: (message: string, at: number) => T | undefined,
  ): Promise<T> {
    const stream = spawn(
      "xcrun",
      [
        "simctl",
        "spawn",
        this.udid,
        "log",
        "stream",
        "--style",
        "ndjson",
        "--level",
        "debug",
        "--predicate",
        predicate,
      ],
      { stdio: ["ignore", "pipe", "inherit"] },
    );
    try {
      const attached = new Promise((resolve) => stream.stdout?.once("data", resolve));
      const found = new Log(this.name, (line) => line).first(stream, (line) => {
        const event = stamped(line);
        return event === undefined ? undefined : read(event.message, event.at);
      });
      await attached;
      simctl("launch", "--terminate-running-process", this.udid, bundle);
      return await found;
    } finally {
      stream.kill();
      try {
        simctl("terminate", this.udid, bundle);
      } catch {}
    }
  }

  close(): void {
    try {
      if (this.#booted) simctl("shutdown", this.udid);
    } finally {
      this.#lock.release();
    }
  }
}
