/**
 * The follower's and the answer's copies (the TS audit's D5). Relay: a query a follower tab asks,
 * answering `rows` rows, crosses the follower's pair to the leader and back and then its worker's
 * port to the page; every hop is a structured clone, counted with the bytes it serializes, and a
 * frame is cloned once a hop: two clones, whatever its size ({@link Channels}). Swap: an answer
 * of `rows` rows naming one file has its file URL swapped for a local one, counting the
 * places the decoder marked for the swap and the files it reads, which is the files' count, not
 * the answer's; a swap that leaves the answer's URL unswapped counts `NaN`, which no bound passes.
 */
import { serialize, deserialize } from "node:v8";

import { Coordinator } from "../../src/browser/coordinator/runtime";
import { Writer } from "../../src/lib/writer";
import { Answers } from "../../src/client/answers";
import { ScriptDecoder } from "../../src/storage/decoder";
import type { Core } from "../../src/client/core";
import { Leader, type RunnerState } from "../../src/worker/leader";
import type { WorkerResponse } from "../../src/worker/protocol";
import { Worker } from "../../src/worker/runtime";
import type { Channels } from "../../../../docs/spec/runtime/tabs.yaml";
import { Signal } from "../../src/lib/signal";
import type { WorkerPage } from "../../src/worker/runtime";

type Relayed = { clones: number; bytes: number };

export class CloneCost {
  private static rows(count: number, file?: string): unknown[] {
    return Array.from({ length: count }, (_, at) => ({
      _creationTime: 1_700_000_000_000 + at,
      _id: `notes_${at}`,
      body: "Lorem ipsum dolor sit amet, consectetur adipiscing elit.",
      tags: ["a", "b"],
      ...(at === 0 && file !== undefined ? { file } : {}),
    }));
  }

  static async relay(rows: number): Promise<Relayed> {
    const counted: Relayed = { clones: 0, bytes: 0 };
    const clone = <T>(frame: T): T => {
      const bytes = serialize(frame);
      counted.clones += 1;
      counted.bytes += bytes.length;
      return deserialize(bytes);
    };
    const answer = CloneCost.rows(rows);
    const runtime: Worker = Object.create(Worker.prototype);
    Object.assign(runtime, {
      pages: new Signal<WorkerPage | undefined>(undefined),
      runner: { query: () => Promise.resolve(answer) },
      store: {
        identity: { held: () => () => undefined },
        scope: { attended: () => () => undefined, deposed: () => () => undefined },
      },
      supervise: () => undefined,
    });
    const leader = new Leader(
      runtime,
      { fence: "f", leaderId: "l" },
      { identity: Object.create(null), storagePath: "p" },
      { dead: () => undefined, attend: () => undefined },
    );
    const follower: Coordinator = Object.create(Coordinator.prototype);
    Object.assign(follower, {
      global: { postMessage: (response: WorkerResponse) => clone(response) },
      pending: new Map(),
    });
    const relayed = Reflect.get(follower, "answer");
    if (typeof relayed !== "function") return counted;
    const posted = Promise.withResolvers<void>();
    const runner: RunnerState = {
      client: "t",
      generation: 1,
      attach: { kind: "attached", provider: 1, gone: new AbortController() },
      hidden: false,
      landing: new Map(),
      framing: new Map(),
      id: "t",
      observed: false,
      post: (response) => {
        relayed.call(follower, clone(response));
        posted.resolve();
      },
      sessions: 0,
      observers: { peers: 0, keys: 0 },
      remoteConfigured: false,
      watches: new Map(),
    };
    leader.handle(runner, { args: ["q", {}, {}], id: 1, op: "call", path: "query" });
    await posted.promise;
    counted.bytes = Math.round(counted.bytes / rows);
    return counted;
  }

  static async swap(rows: number): Promise<number> {
    const file = "https://device.example/__convex_embedded/file/kg2abc";
    const value = Writer.encode((out) => out.value(CloneCost.rows(rows, file)));
    let read = 0;
    const core = {
      store: {
        decoder: new ScriptDecoder(),
        file: {
          readMany: async (ids: string[]) => {
            read += ids.length;
            return ids.map(() => ({}));
          },
        },
      },
      objects: { open: async () => "blob:local", delete: () => undefined },
    };
    const answers = new Answers(core as unknown as Core);
    const decoded = answers.plain({ kind: "returned", value });
    const set = decoded.spots.length;
    const swapped = await answers.swapped(decoded, undefined);
    const first: unknown = Array.isArray(swapped) ? swapped[0] : undefined;
    return Reflect.get(Object(first), "file") === "blob:local" ? set + read : Number.NaN;
  }

  static async lines(): Promise<{ lines: string[]; flat: boolean }> {
    const [small, large] = [await CloneCost.relay(100), await CloneCost.relay(1_000)];
    const gates = [
      [
        "D5",
        "relay clones",
        "structured clones a follower frame",
        100,
        small.clones,
        large.clones,
        2,
      ],
      ["D5", "relay bytes", "bytes cloned a row", 100, small.bytes, large.bytes, 2 * small.bytes],
      [
        "D5",
        "file swap",
        "spots set and files read an answer with one file",
        200,
        await CloneCost.swap(200),
        await CloneCost.swap(2_000),
        2,
      ],
    ] as const;
    const lines = gates.map(([item, name, unit, n, at, atM, most]) => {
      const pass = at <= most && atM <= most;
      return `gate ${JSON.stringify({ item, gate: `${name} (TS)`, unit, n, m: 10 * n, at, atM, bound: `<= ${most}`, pass })}`;
    });
    return { lines, flat: lines.every((line) => line.includes('"pass":true')) };
  }
}
