import { createServer } from "node:http";

import WebSocket, { WebSocketServer } from "ws";

import { record, text } from "../../src/lib/record.ts";

/** One client socket and the deployment socket it is relayed to. */
interface Relayed {
  readonly client: WebSocket;
  readonly deployment: WebSocket;
  /** The query ids this socket subscribed as a writer's markers read, each once it answered. */
  readonly markers: Map<number, boolean>;
}

/**
 * A relay between the client and its deployment, standing in the device process for the network:
 * `unplug` ends every socket as a dropped network does and holds what the client sends next until
 * `replug`, so a write the bench makes meanwhile lands before the client subscribes again; and it
 * records whether each page read the client subscribed since carried Convex's query journal, and
 * counts the transitions that moved a markers read past its first answer, each a rerun
 * (docs/spec/sync/reclaim.yaml, Ahead). The
 * client's own socket lives in its worker, out of the device's reach, so the relay is the seam.
 */
export class Plug {
  readonly url: string;
  readonly #relayed = new Set<Relayed>();
  #held: [Relayed, WebSocket.RawData][] | undefined;
  journals: boolean[] = [];
  markers = 0;

  private constructor(url: string) {
    this.url = url;
  }

  static async open(deployment: string): Promise<Plug> {
    const upstream = new URL(deployment);
    const server = createServer((request, response) => {
      const chunks: Buffer[] = [];
      request.on("data", (chunk: Buffer) => chunks.push(chunk));
      request.on("end", () => {
        const headers = Object.fromEntries(
          Object.entries(request.headers).flatMap(([name, value]) =>
            name === "host" || value === undefined ? [] : [[name, String(value)]],
          ),
        );
        const body = chunks.length === 0 ? undefined : Buffer.concat(chunks);
        fetch(new URL(request.url ?? "/", upstream), {
          method: request.method,
          headers,
          ...(body === undefined ? {} : { body }),
        }).then(
          async (answer) => {
            response.writeHead(answer.status, Object.fromEntries(answer.headers));
            response.end(Buffer.from(await answer.arrayBuffer()));
          },
          () => response.destroy(),
        );
      });
    });
    const sockets = new WebSocketServer({ server });
    await new Promise<void>((listening) => server.listen(0, "127.0.0.1", listening));
    const address = server.address();
    const port = typeof address === "object" && address !== null ? address.port : 0;
    const plug = new Plug(`http://127.0.0.1:${port}`);
    server.unref();
    sockets.on("connection", (client, request) => {
      const target = new URL(request.url ?? "/", upstream);
      target.protocol = upstream.protocol === "https:" ? "wss:" : "ws:";
      const headers = Object.fromEntries(
        Object.entries(request.headers).flatMap(([name, value]) =>
          name.startsWith("sec-websocket") || ["host", "connection", "upgrade"].includes(name)
            ? []
            : [[name, String(value)]],
        ),
      );
      plug.relay(client, new WebSocket(target, { headers }));
    });
    return plug;
  }

  private relay(client: WebSocket, deployment: WebSocket): void {
    const relayed = { client, deployment, markers: new Map<number, boolean>() };
    this.#relayed.add(relayed);
    const opened = new Promise<void>((open) => deployment.once("open", () => open()));
    client.on("message", (data, binary) => {
      if (this.#held !== undefined) {
        this.#held.push([relayed, data]);
        return;
      }
      if (!binary) this.saw(Plug.text(data), relayed.markers);
      void opened.then(() => deployment.send(data, { binary }));
    });
    deployment.on("message", (data, binary) => {
      if (!binary) this.moved(Plug.text(data), relayed.markers);
      client.send(data, { binary });
    });
    const end = () => {
      this.#relayed.delete(relayed);
      client.terminate();
      deployment.terminate();
    };
    client.on("close", end);
    client.on("error", end);
    deployment.on("close", end);
    deployment.on("error", end);
  }

  static text(this: void, data: WebSocket.RawData): string {
    if (Array.isArray(data)) return Buffer.concat(data).toString();
    return Buffer.isBuffer(data) ? data.toString() : Buffer.from(new Uint8Array(data)).toString();
  }

  private saw(frame: string, markers: Map<number, boolean>): void {
    if (!frame.includes("ModifyQuerySet")) return;
    const changes = record(JSON.parse(frame))?.modifications;
    for (const change of Array.isArray(changes) ? changes : []) {
      const added = record(change);
      if (added?.type === "Add" && text(added.udfPath)?.startsWith("_embedded/read/") === true)
        this.journals.push(typeof added.journal === "string");
      const [args] = Array.isArray(added?.args) ? added.args : [];
      if (
        added?.type === "Add" &&
        added.udfPath === "embedded:pull" &&
        typeof added.queryId === "number" &&
        record(record(args)?.request)?.kind === "markers"
      )
        markers.set(added.queryId, false);
    }
  }

  private moved(frame: string, markers: Map<number, boolean>): void {
    if (markers.size === 0 || !frame.includes('"Transition"')) return;
    const changes = record(JSON.parse(frame))?.modifications;
    for (const change of Array.isArray(changes) ? changes : []) {
      const moved = record(change);
      if (moved?.type !== "QueryUpdated" || typeof moved.queryId !== "number") continue;
      const answered = markers.get(moved.queryId);
      if (answered === true) this.markers += 1;
      if (answered === false) markers.set(moved.queryId, true);
    }
  }

  unplug(): void {
    this.#held = [];
    this.journals = [];
    for (const { client, deployment } of this.#relayed) {
      client.terminate();
      deployment.terminate();
    }
  }

  replug(): void {
    const held = this.#held ?? [];
    this.#held = undefined;
    for (const [{ deployment, markers }, data] of held) {
      this.saw(Plug.text(data), markers);
      if (deployment.readyState === WebSocket.OPEN) deployment.send(data);
      else deployment.once("open", () => deployment.send(data));
    }
  }
}
