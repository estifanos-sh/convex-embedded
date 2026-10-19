/**
 * The TypeScript half of the kinds harness (`crates/bench/src/merge/kinds.rs` is the Rust half):
 * `run` replays a history the Rust half wrote through model A on the v2 field (`sim.ts`): a
 * deployment and its devices, the deployment expiring each writer's overrides at its pin,
 * collecting at the floor and opening its head again from its pages every eighth push. It prints
 * the same line per event, so the two ports' traces are compared line for line.
 */
import { readFileSync } from "node:fs";

import type { Value } from "convex/values";

import { EmbeddedInvariantError } from "../../src/lib/error";
import { Writer } from "../../src/sequence/id";
import { encodeEntry, encodeRecord, type Entry, type Record } from "../../src/sequence/op";
import type { Kind } from "../../src/sequence/schema";
import { Values } from "../../src/sequence/values";
import { Hashes } from "../../src/sequence/v2/view";
import { Apps } from "./apps";
import { Deployment, Device, field, type Outcome, short, type Written } from "./sim";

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

const writer = (index: number): Writer => Writer.replica(`kinds replica-${index}`);

/** Pushes between two collections. */
const COLLECT = 8;

const root = (held: { root(hashes: Hashes): Uint8Array }): Uint8Array => held.root(new Hashes());

class Run {
  readonly lines: string[] = [];
  readonly #tally = new Map<Outcome, number>();
  readonly deployment: Deployment;
  readonly devices: Device[];
  readonly #outbox: [Record, Params, boolean][][];
  readonly #inbox: (readonly [Entry, Written | undefined])[][];
  #pushes = 0;
  #reopens: [number, number] = [0, 0];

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

  #device(at: number): Device {
    const device = this.devices[at];
    if (device === undefined) throw new EmbeddedInvariantError(`no device ${at}`);
    return device;
  }

  edit(device: number, params: Params, divergent: boolean): void {
    const record = this.#device(device).author((value) => Apps.mutate(this.kind, value, params));
    if (record === undefined) {
      this.lines.push(`edit d=${device} none`);
      return;
    }
    this.lines.push(
      `edit d=${device} c=${record.counter} base=${field(record).base} record=${short(encodeRecord(record))}`,
    );
    (this.#outbox[device] as [Record, Params, boolean][]).push([record, params, divergent]);
  }

  #broadcast(entry: Entry): void {
    const written = this.deployment.written(entry.seq);
    for (const inbox of this.#inbox) inbox.push([entry, written]);
  }

  push(device: number): void {
    const next = (this.#outbox[device] as [Record, Params, boolean][]).shift();
    if (next === undefined) return;
    const [record, params, divergent] = next;
    const used = divergent ? Apps.diverge(params) : params;
    const held = this.#device(device);
    const [outcome, entry] = this.deployment.push(
      held.writer,
      record,
      held.floor(record.counter),
      (value) => Apps.mutate(this.kind, value, used),
    );
    this.#tally.set(outcome, (this.#tally.get(outcome) ?? 0) + 1);
    this.lines.push(
      `push d=${device} c=${record.counter} ${outcome} seq=${entry.seq} entry=${short(encodeEntry(entry))} root=${short(entry.root ?? new Uint8Array(32))}`,
    );
    this.#broadcast(entry);
    this.#pushes += 1;
    if (this.#pushes % COLLECT === 0) this.#collect();
  }

  /** Every writer's overrides expire at its pin, the deployment collects at the floor, and its head is opened again from its pages. */
  #collect(): void {
    for (const device of this.devices) this.deployment.pin(device.writer, device.pin);
    const entry = this.deployment.collect();
    if (entry !== undefined) {
      this.lines.push(
        `collect seq=${entry.seq} entry=${short(encodeEntry(entry))} root=${short(entry.root ?? new Uint8Array(32))}`,
      );
      this.#broadcast(entry);
    }
    const [tops, same] = this.deployment.reopen();
    this.#reopens[0] += same ? 1 : 0;
    this.#reopens[1] += 1;
    this.lines.push(`reopen seq=${this.deployment.seq} tops=${tops} same=${same}`);
  }

  deliver(device: number, count: number): void {
    const held = this.#device(device);
    const inbox = this.#inbox[device] as (readonly [Entry, Written | undefined])[];
    for (let at = 0; at < count; at++) {
      const message = inbox.shift();
      if (message === undefined) break;
      held.receive(message[0], message[1]);
    }
    this.lines.push(
      `deliver d=${device} seq=${held.seq} root=${short(root(held.canonical))} view=${short(root(held.overlay()))}`,
    );
  }

  step(step: readonly number[]): void {
    const at = (index: number): number => step[index] ?? 0;
    const device = at(1) % this.devices.length;
    if (at(0) === 0) this.edit(device, [at(2), at(3), at(4), at(5)], at(6) === 1);
    else if (at(0) === 1) this.push(device);
    else this.deliver(device, at(2));
  }

  #drain(): void {
    for (let device = 0; device < this.devices.length; device++)
      this.deliver(device, (this.#inbox[device] as unknown[]).length);
  }

  finish(): void {
    while (this.#outbox.some((outbox) => outbox.length > 0))
      for (let device = 0; device < this.devices.length; device++)
        while ((this.#outbox[device] as unknown[]).length > 0) this.push(device);
    this.#drain();
    // Every device caught up, so the floor stands at the head: a collection drops every
    // tombstone the field holds, and once the devices have its drops the next purges them.
    for (let round = 0; round < 2; round++) {
      this.#collect();
      this.#drain();
    }
    const head = root(this.deployment.head);
    const value = Values.encode(this.deployment.head.value());
    let converged = true;
    let pending = 0;
    for (const device of this.devices) {
      pending += device.pending;
      converged &&=
        device.seq === this.deployment.seq &&
        Values.bytes(root(device.canonical), head) === 0 &&
        Values.bytes(root(device.overlay()), head) === 0 &&
        Values.bytes(Values.encode(device.canonical.value()), value) === 0;
    }
    converged &&= pending === 0;
    const archived = this.devices.reduce((sum, device) => sum + device.archived, 0);
    const errors =
      this.deployment.tally.errors +
      this.devices.reduce((sum, device) => sum + device.tally.errors, 0);
    const count = (name: Outcome): number => this.#tally.get(name) ?? 0;
    const tally = this.deployment.tally;
    this.lines.push(
      `end seq=${this.deployment.seq} root=${short(head)} converged=${converged} pending=${pending} merge=${count("merge")} head=${count("head")} archived=${archived} errors=${errors} drops=${tally.drops} purges=${tally.purges} reopens=${this.#reopens[0]}/${this.#reopens[1]}`,
    );
    const first = [this.deployment.tally, ...this.devices.map((device) => device.tally)].find(
      (held) => held.first !== undefined,
    )?.first;
    if (first !== undefined) process.stderr.write(`first error: ${first}\n`);
  }
}

export class Kinds {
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
        const at =
          step < loaded.steps.length ? `step ${step} ${JSON.stringify(loaded.steps[step])}: ` : "";
        run.lines.push(`error ${at}${error instanceof Error ? error.message : String(error)}`);
      }
      for (const line of run.lines) {
        failed ||=
          line.startsWith("error") ||
          line.includes("converged=false") ||
          (line.startsWith("end ") && !line.includes(" errors=0 "));
        process.stdout.write(`${path} ${line}\n`);
      }
    }
    return !failed;
  }
}

/** The value a cost run seeds its field with. */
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
