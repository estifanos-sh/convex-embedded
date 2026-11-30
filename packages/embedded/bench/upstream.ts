import { createConnection, type Socket } from "node:net";
import { connect as connectTls } from "node:tls";

/**
 * The deployment a hop forwards to. An `https:` target is dialed over TLS with its own name as
 * the server name, and the Host of each request head the device sends is the deployment's: a
 * cloud deployment answers only to its own name.
 */
export class Upstream {
  constructor(private readonly target: URL) {}

  dial(): Socket {
    const { protocol, hostname, port } = this.target;
    return protocol === "https:"
      ? connectTls({ host: hostname, port: Number(port === "" ? 443 : port), servername: hostname })
      : createConnection(Number(port), hostname);
  }

  /** A request's head naming the hop becomes one naming the deployment. */
  named(chunk: Buffer): Buffer {
    if (this.target.protocol !== "https:") return chunk;
    const head = chunk.toString("latin1");
    if (!/^(GET|POST|OPTIONS|PUT|HEAD) /.test(head)) return chunk;
    return Buffer.from(head.replace(/^Host: .*$/im, `Host: ${this.target.host}`), "latin1");
  }
}
