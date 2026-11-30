import { createServer, type Server, type Socket } from "node:net";
import { Upstream } from "./upstream";

/**
 * How the hop treats a dial while it is down: `refuse` resets the connection as it is accepted,
 * as a host with no route or no listener does; `drop` accepts it and resets it once the device
 * sent its WebSocket upgrade request, before the handshake's answer; `hang` takes the upgrade
 * request and never answers it, as a route that lost its packets does, until `release` carries it.
 */
export type Fault = "refuse" | "drop" | "hang";

/**
 * The device's one TCP hop to the deployment, which fails every dial as its `fault` says until it
 * is raised, and counts the dials it saw and the connections it carries.
 */
export class Gate {
  dials = 0;
  /** When each dial arrived, on `performance.now()`. */
  readonly dialed: number[] = [];
  private up = false;
  private server: Server | undefined;
  private readonly live = new Set<Socket>();
  /** The device's side of each connection the hop carries through to the deployment. */
  private readonly through = new Set<Socket>();
  /** Each dial `hang` holds, with the bytes the device sent on it. */
  private readonly held = new Map<Socket, Buffer[]>();
  private readonly answering = new Map<Socket, Socket>();
  private paused = false;
  private waiters: { count: number; resolve: () => void }[] = [];
  /** The dials the hop failed or held. */
  failures = 0;

  private readonly upstream: Upstream;

  constructor(
    target: URL,
    private readonly fault: Fault,
  ) {
    this.upstream = new Upstream(target);
  }

  /** Listens on `port`, or on a free one; answers the hop's URL. */
  async open(port = 0): Promise<string> {
    const server = createServer((inbound) => {
      this.dials += 1;
      this.dialed.push(performance.now());
      inbound.on("error", () => undefined);
      if (!this.up) {
        if (this.fault === "refuse") this.fail(inbound);
        else if (this.fault === "drop") inbound.once("data", () => this.fail(inbound));
        else this.hold(inbound);
        return;
      }
      this.carry(inbound, []);
    });
    this.server = server;
    await new Promise<void>((listening) => server.listen(port, "127.0.0.1", listening));
    const address = server.address();
    if (typeof address !== "object" || address === null) throw new Error("the hop has no port");
    return `http://127.0.0.1:${address.port}`;
  }

  /** The connections the hop carries through to the deployment now. */
  get carried(): number {
    return this.through.size;
  }

  /** Resolves once the hop has failed `count` dials. */
  failing(count: number): Promise<void> {
    if (this.failures >= count) return Promise.resolve();
    return new Promise((resolve) => this.waiters.push({ count, resolve }));
  }

  raise(): void {
    this.up = true;
  }

  /** Raises the hop and carries every dial it holds through, its held bytes sent first. */
  release(): void {
    this.up = true;
    const held = [...this.held];
    this.held.clear();
    for (const [inbound, sent] of held) {
      inbound.removeAllListeners("data");
      this.carry(inbound, sent);
    }
  }

  /** The hop keeps what the deployment sends until `resume`, carrying what the device sends. */
  pause(): void {
    this.paused = true;
    for (const [outbound, inbound] of this.answering) {
      outbound.unpipe(inbound);
      outbound.pause();
    }
  }

  resume(): void {
    if (!this.paused) return;
    this.paused = false;
    for (const [outbound, inbound] of this.answering) outbound.pipe(inbound);
  }

  /** The hop goes down: every connection it carries ends, and later dials fail by its fault. */
  lower(): void {
    this.up = false;
    for (const socket of this.live) socket.destroy();
    this.live.clear();
    this.through.clear();
    this.held.clear();
    this.answering.clear();
  }

  close(): void {
    this.lower();
    this.server?.close();
  }

  private hold(inbound: Socket): void {
    const sent: Buffer[] = [];
    this.live.add(inbound);
    this.held.set(inbound, sent);
    inbound.on("close", () => {
      this.live.delete(inbound);
      this.held.delete(inbound);
    });
    inbound.on("data", (chunk: Buffer) => {
      sent.push(chunk);
      if (sent.length === 1) this.failed(inbound);
    });
  }

  private carry(inbound: Socket, sent: readonly Buffer[]): void {
    const outbound = this.upstream.dial();
    outbound.on("error", () => undefined);
    for (const socket of [inbound, outbound]) {
      this.live.add(socket);
      socket.on("close", () => this.live.delete(socket));
    }
    this.through.add(inbound);
    inbound.on("close", () => this.through.delete(inbound));
    this.answering.set(outbound, inbound);
    outbound.on("close", () => this.answering.delete(outbound));
    for (const chunk of sent) outbound.write(this.upstream.named(chunk));
    inbound.on("data", (chunk: Buffer) => outbound.write(this.upstream.named(chunk)));
    if (!this.paused) outbound.pipe(inbound);
    inbound.on("close", () => outbound.destroy());
    outbound.on("close", () => inbound.destroy());
  }

  private fail(socket: Socket): void {
    socket.resetAndDestroy();
    this.failed(socket);
  }

  private failed(_socket: Socket): void {
    this.failures += 1;
    const due = this.waiters.filter((waiting) => waiting.count <= this.failures);
    this.waiters = this.waiters.filter((waiting) => waiting.count > this.failures);
    for (const waiting of due) waiting.resolve();
  }
}
