import { createServer, connect, type Server, type Socket } from "node:net";

/** What one direction of the relay's WebSockets carried: bytes, and the frames they held. */
export interface Carried {
  bytes: number;
  /** Binary frames: the relay protocol's own frames, each a datagram or a control of iroh's. */
  frames: number;
  /** WebSocket control frames: pings, pongs and closes. */
  controls: number;
}

/** What a {@link Tap} counted in each direction, and the connections it carried. */
export interface Tapped {
  connections: number;
  /** From the devices to the relay. */
  up: Carried;
  /** From the relay to the devices. */
  down: Carried;
}

/**
 * One direction of one connection: its bytes, then, once the HTTP head of the upgrade has passed,
 * each WebSocket frame's header read and its payload skipped (RFC 6455, section 5.2).
 */
class Direction {
  private head = true;
  private held: Buffer = Buffer.alloc(0);
  private skip = 0;
  private readonly carried: Carried;

  constructor(carried: Carried) {
    this.carried = carried;
  }

  take(chunk: Buffer): void {
    this.carried.bytes += chunk.length;
    let data = chunk;
    if (this.head) {
      this.held = Buffer.concat([this.held, data]);
      const end = this.held.indexOf("\r\n\r\n");
      if (end < 0) return;
      data = this.held.subarray(end + 4);
      this.held = Buffer.alloc(0);
      this.head = false;
    }
    while (data.length > 0) {
      if (this.skip > 0) {
        const skipped = Math.min(this.skip, data.length);
        this.skip -= skipped;
        data = data.subarray(skipped);
        continue;
      }
      const held = this.held.length === 0 ? data : Buffer.concat([this.held, data]);
      const first = held[0];
      const second = held[1];
      if (first === undefined || second === undefined) {
        this.held = held;
        return;
      }
      const short = second & 0x7f;
      const header =
        2 + (short === 126 ? 2 : short === 127 ? 8 : 0) + ((second & 0x80) === 0 ? 0 : 4);
      if (held.length < header) {
        this.held = held;
        return;
      }
      const length =
        short === 126
          ? held.readUInt16BE(2)
          : short === 127
            ? Number(held.readBigUInt64BE(2))
            : short;
      if ((first & 0x0f) === 2) this.carried.frames += 1;
      else this.carried.controls += 1;
      this.held = Buffer.alloc(0);
      this.skip = length;
      data = held.subarray(header);
    }
  }
}

/**
 * A loopback TCP hop in front of a relay that counts what crosses it: each device's WebSocket to
 * the relay passes through it unchanged, so the frames a session relays are counted where they
 * travel, with no hook in the device.
 */
export class Tap {
  readonly tapped: Tapped = {
    connections: 0,
    up: { bytes: 0, frames: 0, controls: 0 },
    down: { bytes: 0, frames: 0, controls: 0 },
  };
  private readonly live = new Set<Socket>();
  private readonly server: Server;
  /** The hop's `http://` URL, which the devices dial as their relay. */
  url = "";

  private readonly target: URL;

  private constructor(target: URL) {
    this.target = target;
    this.server = createServer((inbound) => this.carry(inbound));
  }

  /** Opens the hop in front of the relay at `relay`, an `http://host:port` URL. */
  static async open(relay: string): Promise<Tap> {
    const tap = new Tap(new URL(relay));
    await new Promise<void>((listening) => tap.server.listen(0, "127.0.0.1", listening));
    const address = tap.server.address();
    if (typeof address !== "object" || address === null)
      throw new Error("the relay's tap has no port");
    tap.url = `http://127.0.0.1:${address.port}`;
    return tap;
  }

  close(): void {
    for (const socket of this.live) socket.destroy();
    this.server.close();
  }

  private carry(inbound: Socket): void {
    this.tapped.connections += 1;
    const outbound = connect(Number(this.target.port), this.target.hostname);
    const up = new Direction(this.tapped.up);
    const down = new Direction(this.tapped.down);
    for (const socket of [inbound, outbound]) {
      this.live.add(socket);
      socket.on("close", () => {
        this.live.delete(socket);
        inbound.destroy();
        outbound.destroy();
      });
      socket.on("error", () => undefined);
    }
    inbound.on("data", (chunk: Buffer) => {
      up.take(chunk);
      outbound.write(chunk);
    });
    outbound.on("data", (chunk: Buffer) => {
      down.take(chunk);
      inbound.write(chunk);
    });
  }
}
