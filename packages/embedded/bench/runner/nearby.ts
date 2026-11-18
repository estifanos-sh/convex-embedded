import { type ChildProcess, execFileSync, fork, spawn } from "node:child_process";
import { mkdtempSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { createInterface } from "node:readline";

import { record } from "./json.ts";

/**
 * The longest any one wait of the check may take before it fails: a hang guard for the harness,
 * never a product clock.
 */
const GUARD = 120_000;

/** One report of a subject (`bench/nearby.ts`), as it sends it. */
interface Report {
  readonly kind: string;
  readonly key?: string;
  readonly link?: number;
  readonly dialed?: boolean;
  readonly ended?: string;
  readonly addresses?: number;
  readonly port?: number;
}

function decodeReport(report: unknown): Report | undefined {
  if (!record(report) || typeof report.kind !== "string") return undefined;
  const text = (field: unknown): string | undefined =>
    typeof field === "string" ? field : undefined;
  const number = (field: unknown): number | undefined =>
    typeof field === "number" ? field : undefined;
  return {
    kind: report.kind,
    key: text(report.key),
    link: number(report.link),
    dialed: typeof report.dialed === "boolean" ? report.dialed : undefined,
    ended: text(report.ended),
    addresses: number(report.addresses),
    port: number(report.port),
  };
}

/** One subject process and the reports it sent that no wait took yet. */
class Device {
  readonly reports: Report[] = [];
  private readonly waiting = new Set<() => void>();
  key = "";
  readonly name: string;
  readonly process: ChildProcess;

  constructor(name: string, process: ChildProcess) {
    this.name = name;
    this.process = process;
    process.on("message", (message) => {
      const report = decodeReport(message);
      if (report === undefined) return;
      this.reports.push(report);
      for (const wake of this.waiting) wake();
    });
    process.on("exit", () => {
      for (const wake of this.waiting) wake();
    });
  }

  /** The first report `wanted` takes, removed; the check fails if the process exits first. */
  take(what: string, wanted: (report: Report) => boolean): Promise<Report> {
    return new Promise((resolve, reject) => {
      const guard = setTimeout(() => {
        this.waiting.delete(look);
        reject(new Error(`nearby: ${this.name} never reported ${what}`));
      }, GUARD);
      const look = (): void => {
        const at = this.reports.findIndex(wanted);
        const found = this.reports[at];
        if (found !== undefined) {
          this.reports.splice(at, 1);
          clearTimeout(guard);
          this.waiting.delete(look);
          resolve(found);
        } else if (this.process.exitCode !== null) {
          clearTimeout(guard);
          this.waiting.delete(look);
          reject(new Error(`nearby: ${this.name} exited before ${what}`));
        }
      };
      this.waiting.add(look);
      look();
    });
  }

  order(order: Record<string, unknown>): void {
    this.process.send(order);
  }
}

/**
 * The `nearby` product check (docs/spec/sync/peers.yaml, Book, Advertised and Dialed): two Node
 * subjects on the addon, each advertising its endpoint by DNS-SD and browsing for the other,
 * find each other's key in their stores' books, then one dials the other by key alone: once at
 * the local addresses its book holds, once through a local `iroh-relay` with none. Each link
 * opens with the peer's key proven by TLS on both ends. No deployment takes part.
 */
export class NearbyCheck {
  private readonly bench: string;
  private readonly subject: string;
  private readonly addon: string;

  constructor(bench: string, subject: string, addon: string) {
    this.bench = bench;
    this.subject = subject;
    this.addon = addon;
  }

  async run(): Promise<boolean> {
    const relay = spawn(this.bench, ["endpoint", "relay"], { stdio: ["pipe", "pipe", "inherit"] });
    const devices: Device[] = [];
    try {
      const url = await this.ready(relay);
      for (const name of ["a", "b"]) {
        const store = join(mkdtempSync(join(tmpdir(), `nearby-${name}-`)), "store.db");
        execFileSync(this.bench, ["book", "lay", store], { stdio: "inherit" });
        devices.push(
          new Device(name, fork(this.subject, [this.addon, url, store], { stdio: "inherit" })),
        );
      }
      const [a, b] = devices;
      if (a === undefined || b === undefined) return false;
      for (const device of devices) {
        const keyed = await device.take("its key", (report) => report.kind === "key");
        device.key = keyed.key ?? "";
        console.log(`nearby ${device.name}: key ${device.key.slice(0, 16)}… port ${keyed.port}`);
      }
      a.order({ kind: "find", key: b.key });
      b.order({ kind: "find", key: a.key });
      for (const [device, other] of [
        [a, b],
        [b, a],
      ] as const) {
        const found = await device.take(`${other.name}'s key in its book`, (report) => {
          return report.kind === "found" && report.key === other.key;
        });
        console.log(
          `nearby ${device.name}: book holds ${other.name} at ${found.addresses} addresses`,
        );
      }
      let pass = true;
      for (const relayOnly of [false, true]) {
        const how = relayOnly ? "relay" : "local";
        a.order({ kind: "dial", key: b.key, relayOnly });
        const dialing = await a.take("its dial", (report) => report.kind === "dialing");
        const dialed = await a.take(`a ${how} link to b`, (report) => {
          return report.kind === "opened" || report.kind === "ended";
        });
        const accepted = await b.take(`a ${how} link from a`, (report) => {
          return report.kind === "opened" && report.dialed === false;
        });
        const opened =
          dialed.kind === "opened" &&
          dialed.key === b.key &&
          dialed.dialed === true &&
          accepted.key === a.key;
        pass &&= opened;
        console.log(
          `gate nearby ${how}: ${opened ? "pass" : "FAIL"} (dialed at ${dialing.addresses} book addresses; a ${dialed.kind} ${dialed.ended ?? ""}, b proved ${accepted.key === a.key ? "a" : "another key"})`,
        );
      }
      return pass;
    } finally {
      for (const device of devices) {
        device.order({ kind: "close" });
        device.process.kill();
      }
      relay.stdin?.end("\n");
    }
  }

  /** The relay's plain URL, from the line it prints once it serves. */
  private ready(relay: ChildProcess): Promise<string> {
    return new Promise((resolve, reject) => {
      const guard = setTimeout(() => reject(new Error("nearby: the relay never served")), GUARD);
      const lines = createInterface({ input: relay.stdout ?? process.stdin });
      lines.once("line", (line) => {
        clearTimeout(guard);
        const [, plain] = line.split(" ");
        if (plain === undefined) reject(new Error(`nearby: the relay printed ${line}`));
        else resolve(plain);
      });
      relay.once("exit", () => reject(new Error("nearby: the relay exited")));
    });
  }
}
