/**
 * The TypeScript half of the kinds harness (`crates/sequence/examples/kinds` is the Rust half):
 * `run` replays a history the Rust half wrote through the deployment and its devices and prints
 * the same line per event, so the two ports' traces are compared line for line; `cost` measures
 * one writer's edits on a field of a given size, as JSON lines per edit kind.
 */
import { readFileSync } from "node:fs";

import type { Value } from "convex/values";

import { EmbeddedInvariantError } from "../../src/lib/error";
import { Pager } from "../../src/sequence/digest";
import { Writer } from "../../src/sequence/id";
import type { Own } from "../../src/sequence/lanes";
import { encodeEntry, encodeRecord, type Entry, type Record } from "../../src/sequence/op";
import type { Kind } from "../../src/sequence/schema";
import { Values } from "../../src/sequence/values";
import { Apps } from "./apps";
import { Candidate } from "./fields";
import { Deployment, Device, field, type Outcome, short } from "./sim";

const compareBytes = Values.bytes;

/** The schemas the harness drives, by name, as the Rust half names them. */
export function named(name: string): Kind | undefined {
  const rich: Kind = { kind: "rich" };
  switch (name) {
    case "text":
      return { kind: "text" };
    case "rich":
      return rich;
    case "list":
      return { kind: "list", item: { kind: "map", fields: [["n", { kind: "count" }]] } };
    case "tree":
    case "cycle":
      return { kind: "tree", item: { kind: "map", fields: [] } };
    case "map":
      return {
        kind: "map",
        fields: [
          ["tags", { kind: "set" }],
          ["score", { kind: "count" }],
        ],
      };
    case "set":
      return { kind: "set" };
    case "count":
      return { kind: "count" };
    case "cell":
      return { kind: "cell" };
    case "doc":
      return {
        kind: "map",
        fields: [
          ["title", rich],
          ["blocks", { kind: "tree", item: { kind: "map", fields: [["content", rich]] } }],
        ],
      };
    case "ids":
      return { kind: "list", item: { kind: "value" } };
    case "optional":
      return { kind: "map", fields: [["cell", { kind: "cell" }]] };
    default:
      return undefined;
  }
}

type Params = readonly [number, number, number, number];

type Message =
  | { readonly entry: Entry; readonly head: Own | undefined }
  | { readonly counter: number; readonly outcome: Outcome };

const writer = (index: number): Writer => Writer.replica(`kinds replica-${index}`);

class Run {
  readonly lines: string[] = [];
  /** The v2 field held to the deployment record for record (`kinds v2`). */
  fields: Candidate | undefined;
  readonly #tally = new Map<Outcome, number>();
  readonly deployment: Deployment;
  readonly devices: Device[];
  readonly #outbox: [Record, Params, boolean][][];
  readonly #inbox: Message[][];

  constructor(
    readonly kind: string,
    writers: number,
  ) {
    const schema = named(kind);
    if (schema === undefined) throw new EmbeddedInvariantError(`no schema ${kind}`);
    this.deployment = new Deployment(schema);
    this.devices = Array.from({ length: writers }, (_, at) => new Device(schema, writer(at)));
    this.#outbox = this.devices.map(() => []);
    this.#inbox = this.devices.map(() => []);
  }

  edit(device: number, params: Params, divergent: boolean): void {
    const record = (this.devices[device] as Device).author((value) =>
      Apps.mutate(this.kind, value, params),
    );
    if (record === undefined) {
      this.lines.push(`edit d=${device} none`);
      return;
    }
    this.lines.push(
      `edit d=${device} c=${record.counter} base=${field(record).base} record=${short(encodeRecord(record))}`,
    );
    (this.#outbox[device] as [Record, Params, boolean][]).push([record, params, divergent]);
  }

  push(device: number): void {
    const next = (this.#outbox[device] as [Record, Params, boolean][]).shift();
    if (next === undefined) return;
    const [record, params, divergent] = next;
    const used = divergent ? Apps.diverge(params) : params;
    const [outcome, entry] = this.deployment.push(
      (this.devices[device] as Device).writer,
      record,
      (value) => Apps.mutate(this.kind, value, used),
    );
    this.#tally.set(outcome, (this.#tally.get(outcome) ?? 0) + 1);
    const last = this.deployment.last;
    if (this.fields !== undefined && entry !== undefined && last !== undefined)
      this.fields.push(
        (this.devices[device] as Device).writer,
        record.counter,
        field(record).base,
        last[0],
        last[2],
        [entry.seq, entry.ops, entry.root ?? new Uint8Array(32), entry.headOf !== undefined],
        [this.deployment.head.render([]), this.deployment.head.retracted],
      );
    if (entry !== undefined) {
      this.lines.push(
        `push d=${device} c=${record.counter} ${outcome} seq=${entry.seq} entry=${short(encodeEntry(entry))} root=${short(entry.root ?? new Uint8Array(32))}`,
      );
      const head = this.deployment.written(entry.seq);
      for (const inbox of this.#inbox) inbox.push({ entry, head });
    } else this.lines.push(`push d=${device} c=${record.counter} ${outcome}`);
    (this.#inbox[device] as Message[]).push({ counter: record.counter, outcome });
  }

  deliver(device: number, count: number): void {
    const held = this.devices[device] as Device;
    const inbox = this.#inbox[device] as Message[];
    for (let at = 0; at < count; at++) {
      const message = inbox.shift();
      if (message === undefined) break;
      if ("entry" in message) held.receive(message.entry, message.head);
      else held.settle(message.counter, message.outcome);
    }
    const [view] = held.view();
    this.lines.push(
      `deliver d=${device} seq=${held.seq} root=${short(new Pager().root(held.canonical))} view=${short(new Pager().root(view))}`,
    );
  }

  step(step: readonly number[]): void {
    const at = (index: number): number => step[index] ?? 0;
    const device = at(1) % this.devices.length;
    if (at(0) === 0) this.edit(device, [at(2), at(3), at(4), at(5)], at(6) === 1);
    else if (at(0) === 1) this.push(device);
    else this.deliver(device, at(2));
  }

  finish(): void {
    while (this.#outbox.some((outbox) => outbox.length > 0))
      for (let device = 0; device < this.devices.length; device++)
        while ((this.#outbox[device] as unknown[]).length > 0) this.push(device);
    for (let device = 0; device < this.devices.length; device++)
      this.deliver(device, (this.#inbox[device] as Message[]).length);
    const root = new Pager().root(this.deployment.head);
    const rendered = Values.encode(this.deployment.head.render([]));
    let converged = true;
    let pending = 0;
    for (const device of this.devices) {
      const [view] = device.view();
      pending += device.pending;
      converged &&=
        device.seq === this.deployment.seq &&
        compareBytes(new Pager().root(device.canonical), root) === 0 &&
        compareBytes(new Pager().root(view), root) === 0 &&
        compareBytes(Values.encode(device.canonical.render([])), rendered) === 0;
    }
    converged &&= pending === 0;
    const archived = this.devices.reduce((sum, device) => sum + device.archived, 0);
    const count = (name: Outcome): number => this.#tally.get(name) ?? 0;
    const tally = this.deployment.tally;
    this.lines.push(
      `end seq=${this.deployment.seq} root=${short(root)} converged=${converged} pending=${pending} merge=${count("merge")} head=${count("head")} none=${count("none")} archived=${archived} rebuilt=${tally.rebuilt} fixups=${tally.fixups} cycles=${tally.cycles} depth=${tally.depth}`,
    );
  }
}

/** Placements between two collections in a `kinds v2` run. */
const COLLECT = 8;

export class Kinds {
  /**
   * Run each history as `run` does with the v2 field beside the deployment, record for record
   * (`fields.ts`), every eighth push expiring each writer's overrides at its pin and collecting at
   * the lowest: the candidate's lines, then its gates, as the Rust half prints them.
   */
  static v2(paths: readonly string[]): boolean {
    let failed = false;
    for (const path of paths) {
      const loaded = JSON.parse(readFileSync(path, "utf8")) as {
        readonly kind: string;
        readonly writers: number;
        readonly steps: readonly (readonly number[])[];
      };
      const schema = named(loaded.kind);
      if (schema === undefined) throw new EmbeddedInvariantError(`no schema ${loaded.kind}`);
      const run = new Run(loaded.kind, loaded.writers);
      const candidate = new Candidate(schema);
      candidate.trace = [];
      run.fields = candidate;
      let pushes = 0;
      let broke: number | undefined;
      for (let at = 0; at < loaded.steps.length; at++) {
        const step = loaded.steps[at] ?? [];
        try {
          run.step(step);
        } catch (error) {
          process.stderr.write(
            `${path} step ${at}: ${error instanceof Error ? error.message : String(error)}\n`,
          );
          broke = at;
          break;
        }
        if (step[0] !== 1) continue;
        pushes += 1;
        if (pushes % COLLECT === 0 && process.env["NOCOLLECT"] === undefined) {
          const pins = run.devices.map((device) => [device.writer, device.pin] as const);
          candidate.expire(pins);
          candidate.collect(Math.min(...pins.map(([, pin]) => pin)));
          candidate.reopen();
        }
      }
      if (broke === undefined)
        try {
          run.finish();
        } catch (error) {
          process.stderr.write(
            `${path} finish: ${error instanceof Error ? error.message : String(error)}\n`,
          );
          broke = loaded.steps.length;
        }
      const lines = [...(candidate.trace ?? [])];
      if (broke !== undefined) lines.push(`error step ${broke}`);
      lines.push(candidate.summary());
      for (const [gate, first] of candidate.gates.firsts)
        process.stderr.write(`${path} ${gate}: ${first}\n`);
      failed ||= broke !== undefined || candidate.failed;
      for (const line of lines) process.stdout.write(`${path} ${line}\n`);
    }
    return !failed;
  }

  /** Run each history; every line prefixed with its path, as the Rust half prints it. */
  static run(paths: readonly string[]): boolean {
    let failed = false;
    for (const path of paths) {
      const loaded = JSON.parse(readFileSync(path, "utf8")) as {
        readonly kind: string;
        readonly writers: number;
        readonly steps: readonly (readonly number[])[];
      };
      const run = new Run(loaded.kind, loaded.writers);
      let step = -1;
      try {
        for (step = 0; step < loaded.steps.length; step++) run.step(loaded.steps[step] ?? []);
        run.finish();
      } catch (error) {
        const at = step < loaded.steps.length ? `step ${step}: ` : "";
        run.lines.push(`error ${at}${error instanceof Error ? error.message : String(error)}`);
      }
      for (const line of run.lines) {
        failed ||= line.startsWith("error") || line.includes("converged=false");
        process.stdout.write(`${path} ${line}\n`);
      }
    }
    return !failed;
  }
}

/** The value a cost run seeds its field with, as the Rust half seeds it. */
export function seeded(kind: string, size: number): Value {
  const letters = (count: number): string =>
    Array.from({ length: count }, (_, at) => String.fromCharCode(97 + (at % 26))).join("");
  const rich = (text: string): Value => ({ marks: [], text });
  switch (kind) {
    case "text":
      return letters(size);
    case "rich":
      return rich(letters(size));
    case "list":
      return Array.from({ length: size }, (_, at) => ({ n: 0, v: at % 100 }));
    case "tree": {
      const width = Math.ceil(Math.sqrt(size));
      const leaves = Math.max(0, Math.floor(size / width) - 1);
      return Array.from({ length: width }, (_, at) => ({
        children: Array.from({ length: leaves }, (__, leaf) => ({ children: [], v: leaf % 100 })),
        v: at % 100,
      }));
    }
    case "map": {
      const fields: { [key: string]: Value } = { score: 0, tags: [] };
      for (let at = 0; at < size; at++) fields[`k${at}`] = at % 100;
      return fields;
    }
    case "set":
      return Array.from({ length: size }, (_, at) => at + 100);
    case "count":
      return size;
    case "cell":
      return 1;
    case "doc":
      return {
        blocks: Array.from({ length: Math.floor(size / 10) }, () => ({
          children: [],
          content: rich(letters(10)),
          type: "p",
        })),
        title: rich(letters(10)),
      };
    default:
      return null;
  }
}

/** xorshift64*, as the Rust half draws its numbers. */
class Random {
  #state: bigint;

  constructor(seed: number) {
    this.#state = (BigInt(seed) * 0x9e3779b97f4a7c15n) & 0xffff_ffff_ffff_ffffn;
    this.#state |= 1n;
  }

  next(): bigint {
    let x = this.#state;
    x ^= x >> 12n;
    x ^= (x << 25n) & 0xffff_ffff_ffff_ffffn;
    x ^= x >> 27n;
    this.#state = x;
    return (x * 0x2545f4914f6cdd1dn) & 0xffff_ffff_ffff_ffffn;
  }

  params(): Params {
    const draw = (): number => Number(this.next() >> 40n);
    return [draw(), draw(), draw(), draw()];
  }
}

const OPS: { readonly [kind: string]: readonly string[] } = {
  text: ["insert", "delete"],
  rich: ["insert", "delete", "mark"],
  list: ["add", "remove", "move", "set", "count"],
  tree: ["add", "remove", "move", "set"],
  map: ["assign", "unset", "tag", "score"],
  set: ["toggle"],
  count: ["add"],
  cell: ["set"],
  doc: ["block add", "block remove", "block move", "block type", "type", "type", "type", "title"],
};

function opName(kind: string, params: Params): string {
  if (kind === "doc" && params[0] % 8 >= 4 && params[0] % 8 < 7)
    return ["content insert", "content delete", "content mark"][params[3] % 3] as string;
  const names = OPS[kind] ?? [];
  return names[params[0] % Math.max(1, names.length)] ?? "edit";
}

interface Sample {
  count: number;
  authorUs: number;
  pushUs: number;
  digestUs: number;
  receiveUs: number;
  rows: number;
  events: number;
}

/** One writer's edits on a field of `size` elements, alone and against a concurrent entry. */
export function cost(
  kind: string,
  size: number,
  edits: number,
  seed: number,
): { readonly [key: string]: unknown }[] {
  const schema = named(kind);
  if (schema === undefined) throw new EmbeddedInvariantError(`no schema ${kind}`);
  const deployment = new Deployment(schema);
  const a = new Device(schema, writer(0));
  const b = new Device(schema, writer(1));
  const value = seeded(kind, size);
  const record = a.author(() => value);
  if (record === undefined) throw new EmbeddedInvariantError("an empty seed");
  const [, first] = deployment.push(a.writer, record, () => value);
  if (first === undefined) throw new EmbeddedInvariantError("the seed wrote nothing");
  a.receive(first, deployment.written(first.seq));
  b.receive(first, deployment.written(first.seq));
  const random = new Random(seed);
  const samples = new Map<string, Sample>();
  const micros = (start: number): number => (performance.now() - start) * 1000;
  for (let at = 0; at < edits; at++) {
    const paramsB = random.params();
    let start = performance.now();
    const concurrent = b.author((held) => Apps.mutate(kind, held, paramsB));
    const authorB = micros(start);
    const params = random.params();
    start = performance.now();
    const mine = a.author((held) => Apps.mutate(kind, held, params));
    const authorA = micros(start);
    const measured: [Device, Record, Params, number, string][] = [];
    if (mine !== undefined) measured.push([a, mine, params, authorA, "alone"]);
    if (concurrent !== undefined) measured.push([b, concurrent, paramsB, authorB, "concurrent"]);
    const entries: [Entry, Outcome, number, Device, string][] = [];
    for (const [device, made, used, authorUs, mode] of measured) {
      start = performance.now();
      const [outcome, entry] = deployment.push(device.writer, made, (held) =>
        Apps.mutate(kind, held, used),
      );
      const pushUs = micros(start);
      start = performance.now();
      new Pager().root(deployment.head);
      const digestUs = micros(start);
      const name = `${opName(kind, used)}/${mode}`;
      const sample = samples.get(name) ?? {
        count: 0,
        authorUs: 0,
        pushUs: 0,
        digestUs: 0,
        receiveUs: 0,
        rows: 0,
        events: 0,
      };
      samples.set(name, sample);
      sample.count++;
      sample.authorUs += authorUs;
      sample.pushUs += pushUs - digestUs;
      sample.digestUs += digestUs;
      sample.rows += deployment.work.rows;
      sample.events += deployment.work.events;
      if (entry !== undefined) entries.push([entry, outcome, made.counter, device, name]);
      else {
        a.settle(made.counter, outcome);
        b.settle(made.counter, outcome);
      }
    }
    for (const [entry, outcome, counter, device, name] of entries) {
      start = performance.now();
      a.receive(entry, deployment.written(entry.seq));
      const receiveUs = micros(start);
      b.receive(entry, deployment.written(entry.seq));
      device.settle(counter, outcome);
      const sample = samples.get(name);
      if (sample !== undefined) sample.receiveUs += receiveUs;
    }
  }
  return [...samples].map(([name, sample]) => {
    const [op, mode] = name.split("/");
    const per = (value: number): number => value / Math.max(1, sample.count);
    return {
      kind,
      size,
      op,
      mode,
      count: sample.count,
      authorUs: per(sample.authorUs),
      pushUs: per(sample.pushUs),
      digestUs: per(sample.digestUs),
      receiveUs: per(sample.receiveUs),
      rows: per(sample.rows),
      events: per(sample.events),
    };
  });
}
