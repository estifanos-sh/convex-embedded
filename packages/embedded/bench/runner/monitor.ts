import { execFileSync } from "node:child_process";
import { basename } from "node:path";

import { median } from "./json.ts";

/** What ran beside one measured run: whether it was quiet, and what made it noisy. */
export class Verdict {
  // Other work past this much of one core, at the median sample, skews a wall-clock run.
  static readonly BUSY = 100;
  readonly samples: number;
  /** The CPU every process outside the race's own tree used, in percent of one core. */
  readonly medianCpu: number;
  readonly maxCpu: number;
  readonly heavy: readonly string[];

  constructor(cpu: readonly number[], heavy: readonly string[]) {
    this.samples = cpu.length;
    this.medianCpu = median(cpu.length === 0 ? [0] : cpu);
    this.maxCpu = Math.max(0, ...cpu);
    this.heavy = heavy;
  }

  get quiet(): boolean {
    return this.heavy.length === 0 && this.medianCpu <= Verdict.BUSY;
  }

  encode(): Record<string, unknown> {
    return {
      quiet: this.quiet,
      samples: this.samples,
      medianCpu: Math.round(this.medianCpu * 10) / 10,
      maxCpu: Math.round(this.maxCpu * 10) / 10,
      heavy: this.heavy,
    };
  }
}

interface Process {
  parent: number;
  cpu: number;
  executable: string;
  arguments: readonly string[];
}

// A script host runs the program its first operand names.
const HOSTS = new Set(["node", "bun", "deno"]);
const TOOLS = new Set(["cargo", "rustc", "wasm-opt"]);
// Matched against the npm package a program belongs to, never a pnpm store directory, whose name
// lists the package's peers (`vite-plus@1.0.0_..._vitest@5.0.2`).
const RUNNERS = /^(@vitest\/.+|vitest|@playwright\/.+|playwright(-core)?)$/;
// Where Playwright installs the browsers it launches, each run's WebKit services included.
const BROWSERS = "ms-playwright";

const program = (process: Process): string => {
  if (HOSTS.has(basename(process.executable))) {
    const script = process.arguments.find((argument) => !argument.startsWith("-"));
    if (script !== undefined) return script;
  }
  return process.executable;
};

/** Whether it is a build, a test runner or a browser, judged by the file it runs alone. */
const heavy = (process: Process): boolean => {
  const file = program(process);
  // A browser's crash handler outlives its parent and idles; it is no load.
  if (basename(file).includes("crashpad_handler")) return false;
  const parts = file.split("/");
  const modules = parts.lastIndexOf("node_modules");
  if (modules >= 0) {
    const pkg = parts.slice(modules + 1);
    const scoped = pkg[0]?.startsWith("@") ?? false;
    return RUNNERS.test(pkg.slice(0, scoped ? 2 : 1).join("/"));
  }
  return TOOLS.has(basename(file)) || parts.includes(BROWSERS);
};

const read = (program: string, args: readonly string[]): string => {
  try {
    return execFileSync(program, args, {
      encoding: "utf8",
      maxBuffer: 1 << 26,
      stdio: ["ignore", "pipe", "ignore"],
    });
  } catch {
    return "";
  }
};

/**
 * Samples the machine each second while a run lasts. A heavy process (a cargo, rustc, wasm-opt,
 * vitest or Playwright, by the file it runs) outside the race's own processes makes the run noisy,
 * and so does other work above one core at the median sample.
 *
 * The race's processes are this one and its descendants, and on macOS every XPC service launchd
 * started for one of them: WebKit's GPU, WebContent and Networking processes are children of
 * launchd, recorded in the pid domain of the browser that asked for them. A process once seen as
 * the race's stays the race's while it runs the same executable (`ours`, shared across runs), so a
 * service its browser leaves exiting is still the race's; so is one launchd already dropped as it
 * exits (`retiring`).
 */
export class Monitor {
  readonly ours: Map<number, string>;
  readonly cpu: number[] = [];
  readonly heavy = new Set<string>();
  #timer: ReturnType<typeof setInterval> | undefined;

  constructor(ours: Map<number, string>) {
    this.ours = ours;
  }

  start(): this {
    this.sample();
    this.#timer = setInterval(() => this.sample(), 1000);
    return this;
  }

  stop(): Verdict {
    clearInterval(this.#timer);
    this.sample();
    return new Verdict(this.cpu, [...this.heavy]);
  }

  sample(): void {
    const processes = this.processes();
    const ours = this.tree(processes);
    for (const pid of ours) {
      const process = processes.get(pid);
      if (process !== undefined) this.ours.set(pid, process.executable);
    }
    let cpu = 0;
    for (const [pid, process] of [...processes].sort(([a], [b]) => a - b)) {
      if (ours.has(pid)) continue;
      cpu += process.cpu;
      if (heavy(process)) {
        this.heavy.add(
          `${pid} ${[process.executable, ...process.arguments].join(" ").slice(0, 160)}`,
        );
      }
    }
    this.cpu.push(cpu);
  }

  /** Every process: `comm` is its executable's path (macOS) or name (Linux), `args` its line. */
  processes(): Map<number, Process> {
    const commands = new Map<number, string>();
    for (const line of read("ps", ["-Ao", "pid=,args="]).split("\n")) {
      const [, pid, command] = /^\s*(\d+)\s+(.*)$/.exec(line) ?? [];
      if (pid !== undefined && command !== undefined) commands.set(Number(pid), command.trim());
    }
    const processes = new Map<number, Process>();
    for (const line of read("ps", ["-Ao", "pid=,ppid=,pcpu=,comm="]).split("\n")) {
      const [, pid, parent, cpu, comm] = /^\s*(\d+)\s+(\d+)\s+(\S+)\s+(.*)$/.exec(line) ?? [];
      if (pid === undefined || parent === undefined || cpu === undefined || comm === undefined) {
        continue;
      }
      let executable = comm.trim();
      const command = commands.get(Number(pid)) ?? executable;
      let args = command.startsWith(executable)
        ? command.slice(executable.length).split(/\s+/).filter(Boolean)
        : undefined;
      if (args === undefined) {
        const words = command.split(/\s+/).filter(Boolean);
        args = words.slice(1);
        if (!executable.includes("/") && words[0] !== undefined) executable = words[0];
      }
      processes.set(Number(pid), {
        parent: Number(parent),
        cpu: Number.parseFloat(cpu) || 0,
        executable,
        arguments: args,
      });
    }
    return processes;
  }

  /** The race's processes: this one, those it started, and their XPC services. */
  tree(processes: Map<number, Process>): Set<number> {
    const ours = new Set([process.pid]);
    for (const [pid, executable] of this.ours) {
      if (processes.get(pid)?.executable === executable) ours.add(pid);
    }
    const hosts = new Map<number, Set<number>>();
    for (;;) {
      const children = new Set<number>();
      for (const [pid, each] of processes) if (ours.has(each.parent)) children.add(pid);
      for (const host of ours) {
        if (hosts.has(host)) continue;
        const services = new Set([...Monitor.services(host)].filter((pid) => processes.has(pid)));
        hosts.set(host, services);
        for (const pid of services) children.add(pid);
      }
      const grown = [...children].filter((pid) => !ours.has(pid));
      if (grown.length === 0) break;
      for (const pid of grown) ours.add(pid);
    }
    for (const pid of this.retiring(processes, ours, hosts)) ours.add(pid);
    return ours;
  }

  /**
   * The services the race's hosts are retiring, which launchd lists no longer: WebKit swaps a
   * page's first WebContent process for another as it navigates, and launchd drops the first from
   * its host's domain while it still exits. Such a process runs the executable of one of the
   * race's heavy services, and no other host of the same executable lists it.
   */
  retiring(
    processes: Map<number, Process>,
    ours: Set<number>,
    hosts: Map<number, Set<number>>,
  ): Set<number> {
    const served = new Set<string>();
    const ran = new Set<string>();
    for (const [host, pids] of hosts) {
      for (const pid of pids) {
        const each = processes.get(pid);
        if (each !== undefined && heavy(each)) {
          served.add(each.executable);
          const owner = processes.get(host);
          if (owner !== undefined) ran.add(owner.executable);
        }
      }
    }
    if (served.size === 0) return new Set();
    const foreign = new Set<number>();
    for (const [pid, each] of processes) {
      if (!ours.has(pid) && ran.has(each.executable)) {
        for (const service of Monitor.services(pid)) foreign.add(service);
      }
    }
    const retiring = new Set<number>();
    for (const [pid, each] of processes) {
      if (!ours.has(pid) && !foreign.has(pid) && each.parent === 1 && served.has(each.executable)) {
        retiring.add(pid);
      }
    }
    return retiring;
  }

  /** The running XPC services launchd started in `host`'s pid domain. */
  static services(host: number): Set<number> {
    if (process.platform !== "darwin") return new Set();
    const printed = read("launchctl", ["print", `pid/${host}`]);
    const start = printed.indexOf("\n\tservices = {\n");
    if (start < 0) return new Set();
    const rest = printed.slice(start + "\n\tservices = {\n".length);
    const block = rest.slice(0, rest.indexOf("\n\t}") < 0 ? undefined : rest.indexOf("\n\t}"));
    const pids = new Set<number>();
    for (const line of block.split("\n")) {
      const first = line.trim().split(/\s+/)[0] ?? "";
      if (/^\d+$/.test(first) && first !== "0") pids.add(Number(first));
    }
    return pids;
  }

  /** The heavy processes running now outside the race's own. */
  static others(ours: Map<number, string>): string[] {
    const monitor = new Monitor(ours);
    monitor.sample();
    return [...monitor.heavy];
  }
}
