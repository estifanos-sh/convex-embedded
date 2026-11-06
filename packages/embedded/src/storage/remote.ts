import type { RemoteOptions } from "./call";
import type { Performer } from "./performer";

/** The replication client's receiver over a host's loop: each call one input, answered by the core. */
export class CoreRemote {
  constructor(private readonly loop: Performer) {}

  async start(options: RemoteOptions): Promise<void> {
    await this.loop.ask({ kind: "start", options });
  }

  /** Stops the client, answering once it has ended. */
  async close(): Promise<void> {
    await this.loop.ask({ kind: "stop" });
  }

  /** Answers `undefined` once the client took the frame, or the reason no core reads it. */
  frame(socket: number, text: string): Promise<string | undefined> {
    return this.loop.frame(socket, text);
  }

  closed(socket: number, reason: string, code?: number): void {
    this.loop.give({ kind: "closed", socket, reason, ...(code === undefined ? {} : { code }) });
  }

  network(online: boolean): void {
    this.loop.give({ kind: "network", online });
  }
}
