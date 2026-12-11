import type { RemoteOptions } from "./call";
import type { Performer } from "./performer";
import type { Receivers, Sockets } from "../../../../docs/spec/runtime/port.yaml";
import type { Replication } from "../../../../docs/spec/runtime/calls.yaml";

/** {@link Receivers} {@link Replication} */
export class CoreRemote {
  constructor(private readonly loop: Performer) {}

  async start(options: RemoteOptions): Promise<void> {
    await this.loop.ask({ kind: "start", options });
  }

  /** {@link Receivers} {@link Replication} */
  async close(): Promise<void> {
    await this.loop.ask({ kind: "stop" });
  }

  /** {@link Sockets} */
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
