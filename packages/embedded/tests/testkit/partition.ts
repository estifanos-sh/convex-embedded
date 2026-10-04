import {
  createServer,
  request as plain,
  type IncomingHttpHeaders,
  type IncomingMessage,
  type OutgoingHttpHeaders,
  type ServerResponse,
} from "node:http";
import { request as secure } from "node:https";
import { connect as tcp, type AddressInfo, type Socket } from "node:net";
import { performance } from "node:perf_hooks";
import type { Duplex } from "node:stream";
import { connect as tls } from "node:tls";

/** Headers that name one hop's connection, which a proxy must not forward (RFC 9110 7.6.1). */
const HOP = new Set([
  "connection",
  "keep-alive",
  "proxy-connection",
  "transfer-encoding",
  "upgrade",
]);

/**
 * A loopback HTTP proxy in front of a deployment that a test can cut: `down` resets every open
 * connection and refuses new ones until `up`, so the client sees a real socket drop and retries
 * against a real refusal, as it would through a lost network.
 *
 * It forwards at the HTTP layer rather than piping bytes, because a hosted deployment is reached
 * over TLS on the default port and routes by the `Host` header (and SNI) it is sent, while the
 * client behind the proxy names the loopback address.
 */
export class Partition {
  private connected = true;
  private readonly sockets = new Set<Duplex>();
  private readonly server = createServer((incoming, outgoing) => this.forward(incoming, outgoing));
  url = "";

  /**
   * `latency` holds each chunk of a socket (the sync protocol's) that many milliseconds in each
   * direction, in order, as a distant deployment would.
   */
  private constructor(
    private readonly target: URL,
    private readonly latency: number,
  ) {
    this.server.on("connection", (socket: Socket) => this.track(socket));
    this.server.on("upgrade", (incoming: IncomingMessage, socket: Duplex, head: Buffer) =>
      this.upgrade(incoming, socket, head),
    );
  }

  static async open(target: string, latency = 0): Promise<Partition> {
    const partition = new Partition(new URL(target), latency);
    await new Promise<void>((done) => partition.server.listen(0, "127.0.0.1", done));
    const address: AddressInfo | string | null = partition.server.address();
    if (address === null || typeof address === "string")
      throw new Error("The partition proxy has no port.");
    partition.url = `http://127.0.0.1:${address.port}`;
    return partition;
  }

  get online(): boolean {
    return this.connected;
  }

  down(): void {
    this.connected = false;
    for (const socket of this.sockets) socket.destroy();
    this.sockets.clear();
  }

  up(): void {
    this.connected = true;
  }

  async close(): Promise<void> {
    this.down();
    await new Promise<void>((done) => this.server.close(() => done()));
  }

  private get secure(): boolean {
    return this.target.protocol === "https:";
  }

  private get port(): number {
    if (this.target.port !== "") return Number(this.target.port);
    return this.secure ? 443 : 80;
  }

  private track(socket: Duplex): void {
    if (!this.connected) {
      socket.destroy();
      return;
    }
    this.sockets.add(socket);
    socket.on("close", () => this.sockets.delete(socket));
    socket.on("error", () => socket.destroy());
  }

  private headers(headers: IncomingHttpHeaders): OutgoingHttpHeaders {
    const forwarded: OutgoingHttpHeaders = {};
    for (const [name, value] of Object.entries(headers))
      if (!HOP.has(name) && value !== undefined) forwarded[name] = value;
    return forwarded;
  }

  private forward(incoming: IncomingMessage, outgoing: ServerResponse): void {
    const upstream = (this.secure ? secure : plain)(
      {
        host: this.target.hostname,
        port: this.port,
        method: incoming.method,
        path: incoming.url,
        headers: { ...this.headers(incoming.headers), host: this.target.host },
        agent: false,
      },
      (answer) => {
        outgoing.writeHead(answer.statusCode ?? 502, this.headers(answer.headers));
        answer.pipe(outgoing);
        answer.on("error", () => outgoing.destroy());
      },
    );
    upstream.on("socket", (socket) => this.track(socket));
    upstream.on("error", () => outgoing.destroy());
    incoming.pipe(upstream);
  }

  private upgrade(incoming: IncomingMessage, client: Duplex, head: Buffer): void {
    const upstream = this.secure
      ? tls({ host: this.target.hostname, port: this.port, servername: this.target.hostname })
      : tcp(this.port, this.target.hostname);
    this.track(upstream);
    const lines = [`${incoming.method ?? "GET"} ${incoming.url ?? "/"} HTTP/1.1`];
    const raw = incoming.rawHeaders;
    for (let index = 0; index + 1 < raw.length; index += 2) {
      const name = raw[index] ?? "";
      lines.push(`${name}: ${name.toLowerCase() === "host" ? this.target.host : raw[index + 1]}`);
    }
    upstream.write(`${lines.join("\r\n")}\r\n\r\n`);
    upstream.write(head);
    for (const socket of [client, upstream])
      socket.on("close", () => {
        client.destroy();
        upstream.destroy();
      });
    this.carry(client, upstream);
    this.carry(upstream, client);
  }

  private carry(from: Duplex, to: Duplex): void {
    if (this.latency === 0) {
      from.pipe(to);
      return;
    }
    let due = 0;
    from.on("data", (chunk: Buffer) => {
      due = Math.max(performance.now() + this.latency, due);
      setTimeout(() => {
        if (!to.destroyed) to.write(chunk);
      }, due - performance.now());
    });
  }
}
