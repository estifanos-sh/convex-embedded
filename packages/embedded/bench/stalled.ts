import { mkdirSync, writeFileSync } from "node:fs";
import { createServer, type IncomingMessage } from "node:http";
import { dirname, join } from "node:path";

import { ConvexHttpClient } from "convex/browser";
import { makeFunctionReference } from "convex/server";
import WebSocket, { WebSocketServer } from "ws";

import { record } from "../src/lib/record";
import type { Row } from "./verdict";
import { Replica } from "./linear/replica";
import type { Venue } from "./search";

const seed = makeFunctionReference<"mutation">("notes:seed");
const signUp = makeFunctionReference<"mutation">("accounts:signUpWithUsernamePassword");
const ids = makeFunctionReference<"query">("notes:ids");

const WRITES = 20;

type Page = { page: string[]; isDone: boolean; continueCursor: string };

/**
 * The `stalled` product check: the deployment's sync worker stops sending transitions on a live
 * socket, as Convex's does while it retries a query update that fell out of retention, and still
 * runs every mutation the socket sends and answers it, and pings. One device on a hop that drops
 * every `Transition` once its first write settled writes `WRITES` notes more; each must reach the
 * deployment, as a Convex client's mutations do on that socket.
 */
export class StalledCheck {
  constructor(private readonly setting: Venue) {}

  async run(): Promise<void> {
    const { url, scale, out, stores, settleMs, guardMs } = this.setting;
    const guard = setTimeout(() => {
      console.error(`stalled: past its guard at ${this.stage}`);
      process.exit(1);
    }, guardMs);
    const failures: string[] = [];
    const held: Record<string, number> = {};
    const hops: Record<string, Record<string, number>> = {};
    for (const kind of ["signed out", "signed in", "authenticated again"] as const) {
      const ran = await this.case(kind, url, stores, settleMs);
      held[kind] = ran.held;
      hops[kind] = ran.counts;
      if (ran.held !== WRITES + 1)
        failures.push(
          `${kind}: the deployment holds ${ran.held} of the device's ${WRITES + 1} writes`,
        );
    }
    clearTimeout(guard);
    const row: Row = { browser: "node", scale, workload: "stalled", ops: WRITES };
    const report = {
      browser: "node",
      rows: [row],
      scale,
      counts: { held, hops },
      check: { pass: failures.length === 0, failures },
    };
    console.log(`stalled: ${JSON.stringify(report.counts)} ${JSON.stringify(report.check)}`);
    if (out !== undefined) {
      const at = `${out}.backend.${scale}.stalled.json`;
      mkdirSync(dirname(at), { recursive: true });
      writeFileSync(at, JSON.stringify(report, null, 2));
    }
    process.exit(failures.length === 0 ? 0 : 1);
  }

  private stage = "open";

  private async case(
    kind: "signed out" | "signed in" | "authenticated again",
    url: string,
    stores: string,
    settleMs: number,
  ): Promise<{ held: number; counts: Record<string, number> }> {
    const hop = new Hop(url);
    const hopped = await hop.open();
    const run = crypto.randomUUID().slice(0, 8);
    const hosted = new ConvexHttpClient(url);
    const device = new Replica(join(stores, `stalled-${run}`, "store.db"), hopped);
    this.stage = `${kind}: open`;
    await device.open(true);
    const access =
      kind === "signed out"
        ? undefined
        : String(
            record(
              record(
                await hosted.mutation(signUp, {
                  username: `stalled-${run}`,
                  password: `correct-horse-${crypto.randomUUID()}`,
                }),
              )?.tokens,
            )?.accessToken,
          );
    const enter = (): Promise<boolean> =>
      new Promise((resolve) => device.auth(async () => access ?? "", resolve));
    if (access !== undefined) {
      this.stage = `${kind}: sign in`;
      await enter();
    }
    const stop = device.watch(
      ids,
      { run, paginationOpts: { numItems: 1000, cursor: null } },
      () => {},
    );
    this.stage = `${kind}: first`;
    await device.mutation(seed, { run, count: 1 });
    await device.holding(device.settled, 1);
    hop.stalled = true;
    if (kind === "authenticated again") void enter();
    this.stage = `${kind}: writes`;
    for (let at = 0; at < WRITES; at += 1) {
      void device.mutation(seed, { run, count: 1 });
      await new Promise((resolve) => setTimeout(resolve, 150));
    }
    const count = async (): Promise<number> =>
      ((await hosted.query(ids, { run, paginationOpts: { numItems: 1000, cursor: null } })) as Page)
        .page.length;
    let held = await count();
    const until = performance.now() + settleMs;
    while (held < WRITES + 1 && performance.now() < until) {
      await new Promise((resolve) => setTimeout(resolve, 200));
      held = await count();
    }
    stop();
    const counts = { ...hop.counts };
    await hop.close();
    await device.destroy().catch(() => {});
    return { held, counts };
  }
}

/**
 * The hop between the device and the deployment: every frame passes, except a `Transition` the
 * deployment sends once `stalled`.
 */
class Hop {
  stalled = false;
  readonly counts: Record<string, number> = {};
  readonly #server = createServer((request, response) => void this.#forward(request, response));
  readonly #sockets = new WebSocketServer({ server: this.#server });

  constructor(private readonly url: string) {
    this.#sockets.on("connection", (client, request) => this.#join(client, request));
  }

  async open(): Promise<string> {
    await new Promise<void>((resolve) => this.#server.listen(0, "127.0.0.1", resolve));
    const address = this.#server.address();
    if (address === null || typeof address === "string") throw new Error("hop: no port");
    return `http://127.0.0.1:${address.port}`;
  }

  async close(): Promise<void> {
    for (const client of this.#sockets.clients) client.terminate();
    await new Promise<void>((resolve) => this.#server.close(() => resolve()));
  }

  #count(name: string): void {
    this.counts[name] = (this.counts[name] ?? 0) + 1;
  }

  #join(client: WebSocket, request: IncomingMessage): void {
    const upstream = new WebSocket(this.url.replace(/^http/, "ws") + (request.url ?? ""));
    const early: [WebSocket.RawData, boolean][] = [];
    upstream.on("open", () => {
      for (const [data, binary] of early.splice(0)) upstream.send(data, { binary });
    });
    client.on("message", (data, binary) => {
      this.#count(`up ${Hop.type(data)}`);
      if (upstream.readyState === WebSocket.OPEN) upstream.send(data, { binary });
      else early.push([data, binary]);
    });
    upstream.on("message", (data, binary) => {
      const type = Hop.type(data);
      if (this.stalled && type === "Transition") {
        this.#count("dropped Transition");
        return;
      }
      this.#count(`down ${type}${this.stalled ? " stalled" : ""}`);
      client.send(data, { binary });
    });
    client.on("close", () => upstream.close());
    upstream.on("close", () => client.close());
    client.on("error", () => upstream.terminate());
    upstream.on("error", () => client.terminate());
  }

  async #forward(
    request: IncomingMessage,
    response: import("node:http").ServerResponse,
  ): Promise<void> {
    const chunks: Buffer[] = [];
    for await (const chunk of request) chunks.push(chunk as Buffer);
    const headers: Record<string, string> = {};
    for (const [key, value] of Object.entries(request.headers))
      if (typeof value === "string" && key !== "host") headers[key] = value;
    const answered = await fetch(this.url + (request.url ?? ""), {
      method: request.method,
      headers,
      body: chunks.length > 0 ? Buffer.concat(chunks) : undefined,
    });
    response.writeHead(answered.status, Object.fromEntries(answered.headers));
    response.end(Buffer.from(await answered.arrayBuffer()));
  }

  static type(data: WebSocket.RawData): string {
    const text = Array.isArray(data)
      ? Buffer.concat(data).toString()
      : Buffer.from(data instanceof ArrayBuffer ? new Uint8Array(data) : data).toString();
    try {
      const parsed: unknown = JSON.parse(text);
      return typeof parsed === "object" && parsed !== null && "type" in parsed
        ? String(parsed.type)
        : "?";
    } catch {
      return "binary";
    }
  }
}
