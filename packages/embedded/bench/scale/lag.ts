import { connect, createServer, type Server, type Socket } from "node:net";

/** A relay to a backend that hands each chunk on `ms` after it arrived, each way, in its order: a
 * network's delay between a client and the deployment, which a local backend has none of. */
export class Lag {
  readonly url: string;
  private readonly server: Server;

  private constructor(server: Server, url: string) {
    this.server = server;
    this.url = url;
  }

  static async open(target: string, ms: number): Promise<Lag> {
    const { hostname, port } = new URL(target);
    const server = createServer((near) => {
      const far = connect(Number(port), hostname);
      Lag.relay(near, far, ms);
      Lag.relay(far, near, ms);
    });
    await new Promise<void>((resolve) => server.listen(0, "127.0.0.1", resolve));
    const address = server.address();
    if (address === null || typeof address === "string")
      throw new Error("the lag relay listens on no port");
    return new Lag(server, `http://127.0.0.1:${address.port}`);
  }

  // Timers of one delay fire in the order they were set, so the chunks keep theirs.
  private static relay(this: void, from: Socket, to: Socket, ms: number): void {
    from.setNoDelay(true);
    from.on("data", (chunk) => setTimeout(() => to.destroyed || to.write(chunk), ms));
    from.on("end", () => setTimeout(() => to.destroyed || to.end(), ms));
    from.on("error", () => to.destroy());
    from.on("close", () => setTimeout(() => to.destroy(), ms));
  }

  close(): void {
    this.server.close();
  }
}
