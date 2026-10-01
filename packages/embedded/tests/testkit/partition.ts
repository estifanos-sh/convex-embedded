import { connect, createServer, type AddressInfo, type Socket } from "node:net";

/**
 * A loopback TCP proxy in front of a deployment that a test can cut: `down` resets every open
 * connection and refuses new ones until `up`, so the client sees a real socket drop and retries
 * against a real refusal, as it would through a lost network.
 */
export class Partition {
  private connected = true;
  private readonly sockets = new Set<Socket>();
  private readonly server = createServer((client) => this.accept(client));
  url = "";

  private constructor(
    private readonly hostname: string,
    private readonly port: number,
  ) {}

  static async open(target: string): Promise<Partition> {
    const { hostname, port } = new URL(target);
    const partition = new Partition(hostname, Number(port));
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

  private accept(client: Socket): void {
    if (!this.connected) {
      client.destroy();
      return;
    }
    const upstream = connect(this.port, this.hostname);
    for (const socket of [client, upstream]) {
      this.sockets.add(socket);
      socket.on("close", () => this.sockets.delete(socket));
      socket.on("error", () => {
        client.destroy();
        upstream.destroy();
      });
    }
    client.pipe(upstream);
    upstream.pipe(client);
  }
}
