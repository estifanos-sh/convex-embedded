/**
 * `unreturned.mjs <socket.mjs> <store directory>`: the `unreturned` gate
 * (docs/spec/sync/pages.yaml, Unreturned; principles.Deterministic). A device on the Node addon
 * speaks to the bench application's deployment in process (`bench/oracle/socket.ts`) through a
 * relay that holds every frame down, so what its watch shows under a pending write is what the
 * device's own run answered. One `gate` line a case.
 */
import { spawn } from "node:child_process";
import { createServer } from "node:http";
import { join } from "node:path";
import { createInterface } from "node:readline";
import { isMainThread, parentPort, workerData } from "node:worker_threads";

import { makeFunctionReference } from "convex/server";
import type { Value } from "convex/values";
import { WebSocketServer } from "ws";

import { EmbeddedClient } from "../src/client/client";
import { record, text } from "../src/lib/record";
import { decodeThreadData, NativeHost } from "../src/node/host";
import { ThreadRunner } from "../src/node/runner";
import { Thread } from "../src/node/thread";
import { benchApplication } from "./linear/application";

const set = makeFunctionReference<"mutation">("watch:set");
const guarded = makeFunctionReference<"query">("watch:guarded");
const mine = makeFunctionReference<"query">("watch:mine");

const GROUP = "team";

/** A Convex Auth token of `u1`'s session, as the socket's deployment reads it, never expiring. */
const TOKEN = [
  { alg: "none" },
  {
    iss: "https://oracle.convex.cloud/components/auth",
    sub: "session-u1",
    iat: 0,
    exp: 4_000_000_000,
  },
  {},
]
  .map((part) => Buffer.from(JSON.stringify(part)).toString("base64url"))
  .join(".");

/** `socket.mjs bench`: one line in, one line out, in order. */
class Deployment {
  private readonly child;
  private readonly answers: ((line: string) => void)[] = [];

  constructor(socket: string) {
    this.child = spawn("node", ["--enable-source-maps", socket, "bench"], {
      stdio: ["pipe", "pipe", "inherit"],
    });
    createInterface({ input: this.child.stdout }).on("line", (line) =>
      this.answers.shift()?.(line),
    );
    this.child.once("exit", (code) => {
      if (this.answers.length > 0) throw new Error(`socket.mjs exited ${code} unanswered`);
    });
  }

  async ask(line: object): Promise<Record<string, unknown>> {
    const answered = new Promise<string>((resolve) => this.answers.push(resolve));
    this.child.stdin.write(`${JSON.stringify(line)}\n`);
    return record(JSON.parse(await answered)) ?? {};
  }

  /** Another client's mutation. */
  async other(udfPath: string, args: Record<string, Value>): Promise<void> {
    const frame = JSON.stringify({ type: "Mutation", requestId: 0, udfPath, args: [args] });
    const { frames } = await this.ask({ session: 1, other: frame });
    const answer = Array.isArray(frames) ? record(JSON.parse(String(frames[0]))) : undefined;
    if (answer?.success !== true) throw new Error(`${udfPath}: ${JSON.stringify(answer)}`);
  }

  close(): void {
    this.child.stdin.end();
  }
}

type Flow = { kind: "open" } | { kind: "held"; frames: string[] };

/** The sync socket the device dials, its frames down held while asked. */
class Relay {
  private flow: Flow = { kind: "open" };
  private send: (frame: string) => void = () => {};
  private readonly pushed = Promise.withResolvers<void>();

  private constructor(
    private readonly deployment: Deployment,
    readonly url: string,
    private readonly close: () => void,
  ) {}

  static async open(deployment: Deployment): Promise<Relay> {
    const server = createServer((_request, response) => response.writeHead(404).end());
    const sockets = new WebSocketServer({ server });
    await new Promise<void>((listening) => server.listen(0, "127.0.0.1", listening));
    const address = server.address();
    const port = typeof address === "object" && address !== null ? address.port : 0;
    const relay = new Relay(deployment, `http://127.0.0.1:${port}`, () => {
      for (const client of sockets.clients) client.terminate();
      server.close();
    });
    sockets.on("connection", (socket) => {
      relay.send = (frame) => socket.send(frame);
      void deployment.ask({ connect: true });
      socket.on("message", (data) => {
        if (!Buffer.isBuffer(data)) throw new Error("the device sent no one buffer");
        void relay.up(data.toString());
      });
    });
    return relay;
  }

  private async up(frame: string): Promise<void> {
    const sent = record(JSON.parse(frame));
    const { frames } = await this.deployment.ask({ frame });
    for (const down of Array.isArray(frames) ? frames.map(String) : []) {
      if (this.flow.kind === "held") this.flow.frames.push(down);
      else this.send(down);
    }
    if (this.flow.kind === "held" && text(sent?.type) === "Mutation") this.pushed.resolve();
  }

  hold(): void {
    this.flow = { kind: "held", frames: [] };
  }

  /** Resolves once the deployment has answered a push sent while held. */
  answered(): Promise<void> {
    return this.pushed.promise;
  }

  release(): void {
    if (this.flow.kind !== "held") return;
    const { frames } = this.flow;
    this.flow = { kind: "open" };
    for (const frame of frames) this.send(frame);
  }

  stop(): void {
    this.close();
  }
}

/** A query the device watches: the bodies it shows, and each wait for what it shows next. */
class Watched {
  bodies: readonly string[] | undefined;
  private readonly waits = new Set<() => void>();
  id: string | undefined;

  constructor(device: EmbeddedClient, query: typeof guarded) {
    device.onUpdate(
      query,
      { group: GROUP },
      (answer: unknown) => {
        const rows = Array.isArray(answer) ? answer.map((row: unknown) => record(row)) : [];
        this.bodies = rows.map((row) => String(row?.body));
        this.id = text(rows[0]?._id);
        for (const wait of this.waits) wait();
      },
      (error: Error) => {
        throw error;
      },
    );
  }

  shows(body: string): Promise<void> {
    return new Promise((done) => {
      const look = (): void => {
        if (this.bodies?.[0] !== body) return;
        this.waits.delete(look);
        done();
      };
      this.waits.add(look);
      look();
    });
  }
}

const run = async (
  socket: string,
  path: string,
  held: boolean,
): Promise<{ held: string | undefined; released: string | undefined }> => {
  const deployment = new Deployment(socket);
  await deployment.other("watch:seed", { run: GROUP, count: 1, bytes: 1 });
  await deployment.other("watch:bump", { run: GROUP, n: 0, body: "before" });
  await deployment.other("watch:seed", { run: `member-${GROUP}`, count: 1, bytes: 1 });
  const relay = await Relay.open(deployment);
  const remote = { url: relay.url };
  const device = new EmbeddedClient({
    hosted: remote,
    runner: new ThreadRunner({
      application: () => Promise.resolve(benchApplication()),
      entry: new URL(import.meta.url),
      path,
      remote,
      start: ({ bundle }) => ({ data: { application: "", path, bundle } }),
    }),
  });
  try {
    await device.open();
    await new Promise<void>((signed) =>
      device.setAuth(
        () => Promise.resolve(TOKEN),
        (authenticated) => {
          if (authenticated) signed();
        },
      ),
    );
    // The membership row's body is `seed`'s first.
    if (held) await new Watched(device, mine).shows("0:");
    const watched = new Watched(device, guarded);
    await watched.shows("before");
    relay.hold();
    await device.mutation(set, { id: watched.id, body: "after" });
    await device.flush();
    await relay.answered();
    await device.flush();
    const shown = watched.bodies?.[0];
    relay.release();
    await watched.shows("after");
    await device.flush();
    return { held: shown, released: watched.bodies?.[0] };
  } finally {
    await device.close();
    relay.stop();
    deployment.close();
  }
};

/** The bench's build emits no application module, so its store thread reads the layout here. */
class PackedHost extends NativeHost {
  override schema() {
    return benchApplication().storeSchema();
  }
}

if (isMainThread) {
  const [socket, directory] = process.argv.slice(2);
  if (socket === undefined || directory === undefined)
    throw new Error("usage: unreturned.mjs <socket.mjs> <store directory>");
  const cases = [
    ["a membership row the device holds: its own run shows its write", true, "after"],
    ["a membership row the device lacks: the deployment's answer stands", false, "before"],
  ] as const;
  for (const [at, [name, held, expected]] of cases.entries()) {
    const shown = await run(socket, join(directory, `${at}.db`), held);
    const pass = shown.held === expected && shown.released === "after";
    if (!pass) process.exitCode = 1;
    process.stdout.write(
      `gate ${JSON.stringify({ gate: `unreturned: ${name}`, pass, expected, ...shown })}\n`,
    );
  }
} else {
  const data = decodeThreadData(workerData);
  if (parentPort === null || data === undefined) throw new Error("the store thread has no client");
  new Thread(parentPort, new PackedHost(NativeHost.artifact(), data));
}
