/**
 * The models' oracle (`lake exe oracle`, `lean/Main.lean`) and each port held to it: the oracle
 * draws a domain's trace from a seed, and the oracle and every port print one canonical line (keys
 * sorted) per sequence or call of the same trace file. A port is right when its lines equal the
 * oracle's; a red names the first line that parts and the op of the trace that produced it. A
 * port's `plain` control (every record unframed, so no rank is compared) must part from the oracle
 * on some line, or the comparison would hold for a port that ranks nothing; the held domain's
 * (no own record waits) likewise, and its first parted line must be a landing, the only op a push
 * to the deployment is, or it would hold for a port that never waits; the outbox domain's (no
 * carried call replayed) at a rot, the one fault whose reopen empties the store; the outcome
 * domain's (every run applied) at a run, the one op that decides what a record settles as; the
 * pages domain's (every fetched answer taken up) at a take, the one op that decides whether a
 * page holds its answer; the peer domain's (every opened link a member's) at an admission, the one
 * op that decides whether a session takes a link; the admit domain's (every held field taken) at
 * a field's check, the one op that decides whether a held record is refused. A port that
 * stops on an error parts at every line it did not print. A held port's landing line, and every
 * outbox line, also carries its `cost`, counters the oracle has no model of: the comparison drops
 * it and sums it by field (the outbox's under its domain). A red also carries the trace
 * shrunk: cut at the first parted op, then delta debugging by halving chunks over the remaining
 * ops, a candidate kept only when the oracle accepts it and the port still parts, written beside
 * the trace as `.min.json`.
 */
import { spawnSync } from "node:child_process";
import { readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";

import { type Json, record, records } from "./json.ts";
import type { Workspace } from "./workspace.ts";

export type Domain =
  | "register"
  | "staging"
  | "held"
  | "outbox"
  | "outcome"
  | "pages"
  | "peer"
  | "admit";

export const decodeDomain = (input: string | undefined): Domain | undefined =>
  input === "register" ||
  input === "staging" ||
  input === "held" ||
  input === "outbox" ||
  input === "outcome" ||
  input === "pages" ||
  input === "peer" ||
  input === "admit"
    ? input
    : undefined;

/** The op a domain's plain control must first part at, and its name in a red. */
const PLAIN: Partial<Record<Domain, readonly [op: string, name: string]>> = {
  held: ["land", "landing"],
  outbox: ["rot", "rot"],
  outcome: ["ran", "run"],
  pages: ["take", "take-up"],
  peer: ["admit", "admission"],
  admit: ["field", "check"],
};

/** A program printing a domain's lines for the trace path after `args`, then `plain` for its
 * control. */
export interface Port {
  readonly name: string;
  readonly program: string;
  readonly args: readonly string[];
}

/** A field's counters, summed over its landings. */
export type Cost = Readonly<Record<string, number>>;

/** One port's comparison with the oracle on one trace, and its landings' costs by field. */
interface Parity {
  readonly trace: string;
  readonly port: string;
  readonly lines: number;
  readonly parted: number;
  readonly plainParted: number;
  readonly uncovered: number;
  readonly red: readonly string[];
  readonly costs: ReadonlyMap<string, Cost>;
}

/** What of a trace's sequences the ports cover: none holding an item name, and none with two
 * framed records of one rank writing one name. */
interface Coverage {
  readonly sequences: number;
  readonly covered: number;
  readonly items: number;
  readonly tied: number;
  readonly orders: number;
}

export class Oracle {
  readonly domain: Domain;
  private readonly workspace: Workspace;
  private readonly lean: string;
  private built: string | undefined;

  constructor(workspace: Workspace, domain: Domain) {
    this.workspace = workspace;
    this.domain = domain;
    this.lean = join(workspace.root, "lean");
  }

  /** The trace `seed` names at `n`, written to `path`. */
  draw(seed: number, n: number, path: string): void {
    writeFileSync(path, this.oracle("gen", String(seed), String(n)));
  }

  /** The oracle's lines for the trace at `path`, as the ports print them. */
  lines(path: string): string[] {
    return Oracle.split(this.oracle("check", path)).map((line) =>
      this.domain === "register"
        ? Oracle.folds(JSON.parse(line))
        : Oracle.canonical(JSON.parse(line)),
    );
  }

  /**
   * The register trace at `source` cut to the sequences the ports cover, written to `path`.
   * Covered: no item name (`#`: a list's or tree's moves, which the chunk core ranks under one
   * floor an item and the model under one a field), and no two framed records of one rank writing
   * one name (the model's P2: a stamp and a chain).
   */
  private cover(source: string, path: string): Coverage {
    const sequences = records(JSON.parse(readFileSync(source, "utf8")));
    let items = 0;
    let tied = 0;
    const covered = sequences.filter((sequence) => {
      const listed = records(sequence.records);
      if (listed.some((held) => Oracle.written(held).some(([, name]) => name.includes('"#"')))) {
        items += 1;
        return false;
      }
      const ranks = new Map<string, Json[]>();
      for (const held of listed)
        if (typeof held.principal === "string") {
          const rank = JSON.stringify([held.L, held.chain]);
          ranks.set(rank, [...(ranks.get(rank) ?? []), held]);
        }
      const ties = [...ranks.values()].some((same) =>
        same.some((a, index) => same.slice(index + 1).some((b) => Oracle.touch(a, b))),
      );
      tied += Number(ties);
      return !ties;
    });
    writeFileSync(path, JSON.stringify(covered));
    const orders = covered.reduce(
      (sum, sequence) => sum + (Array.isArray(sequence.orders) ? sequence.orders.length : 0),
      0,
    );
    return { sequences: sequences.length, covered: covered.length, items, tied, orders };
  }

  /**
   * Each port against the oracle on the trace at `source` (a register trace cut to what the ports
   * cover, at `path`), each comparison printed as one line. A `drawn` trace is generated to be
   * covered, so a sequence of it the ports do not cover is red; a fixture's are only printed.
   */
  compare(
    trace: string,
    source: string,
    path: string,
    ports: readonly Port[],
    drawn: boolean,
  ): Parity[] {
    const coverage = this.domain === "register" ? this.cover(source, path) : undefined;
    if (coverage === undefined) writeFileSync(path, readFileSync(source));
    const ours = this.lines(path);
    return ports.map((port) => {
      const parity = this.against(
        trace,
        path,
        ours,
        port,
        drawn && coverage !== undefined ? coverage.sequences - coverage.covered : 0,
      );
      const { red, costs, ...counts } = parity;
      console.log(JSON.stringify({ domain: this.domain, ...coverage, ...counts }));
      return parity;
    });
  }

  /** `port`'s lines and its control's for the trace at `path`, against the oracle's `ours`. */
  private against(
    trace: string,
    path: string,
    ours: readonly string[],
    port: Port,
    uncovered: number,
  ): Parity {
    const costs = new Map<string, Record<string, number>>();
    const read = (plain: boolean): string[] =>
      this.printed(port, path, plain).map(({ line, field, cost }) => {
        if (!plain && cost !== undefined) {
          const sums = costs.get(field) ?? {};
          for (const [counter, count] of Object.entries(cost))
            if (typeof count === "number") sums[counter] = (sums[counter] ?? 0) + count;
          costs.set(field, sums);
        }
        return line;
      });
    const theirs = read(false);
    const lines = Math.max(ours.length, theirs.length);
    let parted = 0;
    let first: number | undefined;
    for (let index = 0; index < lines; index++) {
      if (ours[index] === theirs[index]) continue;
      parted += 1;
      first ??= index;
    }
    const plain = read(true);
    const plainParts = plain.flatMap((line, index) => (line === ours[index] ? [] : [index]));
    const plainParted = plainParts.length;
    const red: string[] = [];
    if (uncovered > 0)
      red.push(`${this.domain} ${trace}: ${uncovered} drawn sequences are not covered`);
    if (first !== undefined)
      red.push(
        `${this.domain} ${trace} ${port.name}: ${parted} of ${lines} lines part; the first, ` +
          this.parting(path, first, ours[first], theirs[first], port.name) +
          this.shrink(path, first, port, Oracle.erred(theirs[first])),
      );
    if (plainParted === 0)
      red.push(`${this.domain} ${trace} ${port.name}: the plain control parted from no line`);
    else if (PLAIN[this.domain] !== undefined) {
      const [want, name] = PLAIN[this.domain] ?? ["", ""];
      const index = plainParts[0] ?? 0;
      const op = this.op(path, index);
      if (!Array.isArray(op) || op[0] !== want)
        red.push(
          `${this.domain} ${trace} ${port.name}: the plain control first parts at line ${index + 1}, ` +
            `op ${JSON.stringify(op)}, not a ${name}`,
        );
    }
    return { trace, port: port.name, lines, parted, plainParted, uncovered, red, costs };
  }

  /** `port`'s lines for the trace at `path`, each with its field and the cost it carries. */
  private printed(
    port: Port,
    path: string,
    plain: boolean,
    quiet = false,
  ): { line: string; field: string; cost: Record<string, unknown> | undefined }[] {
    return Oracle.split(
      this.workspace.read(port.program, [...port.args, path, ...(plain ? ["plain"] : [])], {
        check: false,
        quiet,
      }),
    ).map((text) => {
      const line: unknown = JSON.parse(text);
      if (!record(line) || !record(line.cost))
        return { line: Oracle.canonical(line), field: this.domain, cost: undefined };
      const { cost, ...outcome } = line;
      const field = typeof line.field === "string" ? line.field : this.domain;
      return { line: Oracle.canonical(outcome), field, cost };
    });
  }

  /**
   * The trace at `path` cut after the op at `first`, a held trace's to the parted op's field (its
   * fields share no state), then reduced by delta debugging to ops that still part `port` from the
   * oracle, written to `path` + `.min.json`; the red's closing words. Each test is one oracle run
   * and one port run, and a candidate the oracle refuses (exit status) is not a trace and is
   * skipped; one parts only as the trace did, its first parted line the port's error line exactly
   * when the trace's was, so a candidate the port cannot take (an op on an item its view lacks)
   * does not stand in for a red it can. Chunks halve from half the ops to one, each tried removed
   * once against the ops still kept, so the halving costs at most 2n tests for n ops; the one-op
   * pass repeats until it removes none, so the shrink ends when no chunk can be removed.
   */
  private shrink(path: string, first: number, port: Port, erred: boolean): string {
    const trace: unknown = JSON.parse(readFileSync(path, "utf8"));
    const key = Array.isArray(trace)
      ? undefined
      : record(trace) && "calls" in trace
        ? "calls"
        : "ops";
    const all: unknown = key === undefined ? trace : record(trace) ? trace[key] : undefined;
    if (!Array.isArray(all)) return "";
    const build = (ops: unknown[]): unknown =>
      key === undefined || !record(trace) ? ops : { ...trace, [key]: ops };
    const candidate = path + ".candidate.json";
    let tests = 0;
    const parts = (ops: unknown[]): boolean => {
      tests += 1;
      writeFileSync(candidate, JSON.stringify(build(ops)));
      const ran = spawnSync(this.binary(), [this.domain, "check", candidate], {
        cwd: this.lean,
        env: this.workspace.environment(),
        encoding: "utf8",
        maxBuffer: 1 << 30,
        stdio: ["ignore", "pipe", "ignore"],
      });
      if (ran.status !== 0) return false;
      const ours = Oracle.split(ran.stdout).map((line) =>
        this.domain === "register"
          ? Oracle.folds(JSON.parse(line))
          : Oracle.canonical(JSON.parse(line)),
      );
      const theirs = this.printed(port, candidate, false, true).map(({ line }) => line);
      for (let index = 0; index < Math.max(ours.length, theirs.length); index++)
        if (ours[index] !== theirs[index]) return Oracle.erred(theirs[index]) === erred;
      return false;
    };
    let ops: unknown[] = key === undefined ? [all[first]] : all.slice(0, first + 1);
    if (key === undefined && !parts(ops)) ops = all;
    const parted: unknown = all[first];
    if (this.domain === "held" && Array.isArray(parted)) {
      const field = ops.filter((op) => Array.isArray(op) && op[1] === parted[1]);
      if (field.length < ops.length && parts(field)) ops = field;
    }
    for (let size = Math.ceil(ops.length / 2); ops.length >= 2; size = Math.ceil(size / 2)) {
      let removed = false;
      for (let at = 0; at < ops.length;) {
        const complement = [...ops.slice(0, at), ...ops.slice(at + size)];
        if (complement.length > 0 && parts(complement)) {
          ops = complement;
          removed = true;
        } else at += size;
      }
      if (size === 1 && !removed) break;
    }
    const minimal = path + ".min.json";
    writeFileSync(minimal, JSON.stringify(build(ops)));
    return `; shrunk to ${ops.length} of ${all.length} ops in ${tests} tests, ${minimal}`;
  }

  private oracle(...args: string[]): string {
    return this.workspace.read(this.binary(), [this.domain, ...args], { cwd: this.lean });
  }

  /**
   * The built oracle, run directly: `lake exe` re-reads the workspace before every run, about
   * 3.7e9 instructions against 0.23e9 for the binary, paid again for every shrink candidate.
   */
  private binary(): string {
    if (this.built === undefined) {
      this.workspace.read("lake", ["build", "oracle"], { cwd: this.lean });
      this.built = join(this.lean, ".lake", "build", "bin", "oracle");
    }
    return this.built;
  }

  /** The op of the trace at `path` that produces line `index + 1`. */
  private op(path: string, index: number): unknown {
    const trace: unknown = JSON.parse(readFileSync(path, "utf8"));
    return this.domain === "register"
      ? records(trace)[index]?.name
      : record(trace) && Array.isArray(trace.calls)
        ? trace.calls[index]
        : record(trace) && Array.isArray(trace.ops)
          ? trace.ops[index]
          : undefined;
  }

  /** Line `index + 1`, the trace's op that produced it, and the first value at which it parts. */
  private parting(
    path: string,
    index: number,
    ours: string | undefined,
    theirs: string | undefined,
    port: string,
  ): string {
    const op = this.op(path, index);
    const [a, b] = [ours, theirs].map((line): unknown =>
      line === undefined ? undefined : JSON.parse(line),
    );
    const [at, left, right] = Oracle.first(a, b, "");
    return (
      `line ${index + 1} (op ${JSON.stringify(op)}), at ${at === "" ? "the line" : at}: ` +
      `oracle ${JSON.stringify(left)} ${port} ${JSON.stringify(right)}`
    );
  }

  /** The path of the first value at which `a` and `b` differ, and the two values there. */
  private static first(a: unknown, b: unknown, at: string): [string, unknown, unknown] {
    if (Array.isArray(a) && Array.isArray(b)) {
      for (let index = 0; index < Math.max(a.length, b.length); index++)
        if (Oracle.canonical(a[index]) !== Oracle.canonical(b[index]))
          return Oracle.first(a[index], b[index], `${at}[${index}]`);
    } else if (record(a) && record(b)) {
      for (const key of [...new Set([...Object.keys(a), ...Object.keys(b)])].sort())
        if (Oracle.canonical(a[key]) !== Oracle.canonical(b[key]))
          return Oracle.first(a[key], b[key], `${at}.${JSON.stringify(key)}`);
    }
    return [at, a, b];
  }

  /** Whether a port's line is the error it stopped on. */
  private static erred(line: string | undefined): boolean {
    if (line === undefined) return true;
    const parsed: unknown = JSON.parse(line);
    return record(parsed) && "error" in parsed;
  }

  private static split(output: string): string[] {
    return output.trim() === "" ? [] : output.trim().split("\n");
  }

  /** A canonical spelling of `value`: every object's keys in order. */
  private static canonical(value: unknown): string {
    return Array.isArray(value)
      ? `[${value.map((each) => Oracle.canonical(each)).join(",")}]`
      : record(value)
        ? `{${Object.keys(value)
            .sort()
            .map((key) => `${JSON.stringify(key)}:${Oracle.canonical(value[key])}`)
            .join(",")}}`
        : JSON.stringify(value);
  }

  /** What the ports print of a register line: its folds, without its checks of the input. */
  private static folds(line: unknown): string {
    return Oracle.canonical(
      record(line)
        ? {
            name: line.name,
            devices: line.devices,
            orders: records(line.orders).map(({ commit, deployment, rank }) => ({
              commit,
              deployment,
              rank,
            })),
          }
        : line,
    );
  }

  /** The names a record's ops write, each spelled without its closing bracket, and whether the op
   * strips every name it opens. */
  private static written(held: Json): [boolean, string][] {
    return (Array.isArray(held.ops) ? held.ops : []).flatMap((op: unknown) =>
      Array.isArray(op) ? [[op[0] === "strip", JSON.stringify(op[1]).slice(0, -1)]] : [],
    );
  }

  /** Whether two records write one name: one's op names it, or strips a name the other's names. */
  private static touch(a: Json, b: Json): boolean {
    const opens = (prefix: string, name: string): boolean =>
      name.startsWith(prefix) && name.slice(prefix.length).startsWith(",");
    return Oracle.written(a).some(([strips, name]) =>
      Oracle.written(b).some(
        ([others, other]) =>
          name === other || (strips && opens(name, other)) || (others && opens(other, name)),
      ),
    );
  }
}
