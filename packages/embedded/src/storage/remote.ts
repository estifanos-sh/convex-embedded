import { EmbeddedInvariantError } from "../lib/error";
import type { HostRequest, NativeRemote, RemoteIdentity, RemoteOptions, Scope, Tick } from "./call";
import type { Loop } from "./loop";

/** The replication client's receiver over a host's loop: each call one input, answered by the core. */
export class CoreRemote implements NativeRemote {
  constructor(private readonly loop: Loop) {}

  async start(options: RemoteOptions): Promise<void> {
    await this.loop.ask((call) => ({ kind: "start", call, options }));
  }

  /** Stops the client, answering once it has ended. */
  async close(): Promise<void> {
    await this.loop.ask((call) => ({ kind: "stop", call }));
  }

  async pull(localProgress: boolean): Promise<Tick> {
    const answer = await this.loop.ask((call) => ({ kind: "pull", call, localProgress }));
    if (answer.kind !== "tick") throw unexpected();
    return answer.tick;
  }

  async identity(): Promise<RemoteIdentity> {
    const answer = await this.loop.ask((call) => ({ kind: "identity", call }));
    if (answer.kind !== "identity") throw unexpected();
    return answer.identity;
  }

  async scopeWrite(scope: Scope): Promise<void> {
    await this.loop.ask((call) => ({ kind: "scope", call, scope }));
  }

  async next(): Promise<HostRequest[]> {
    throw pushed();
  }

  async answer(): Promise<void> {
    throw pushed();
  }

  /** Answers once the client took the frame; `false` once no client reads them. */
  frame(socket: number, text: string): Promise<boolean> {
    return this.loop.frame(socket, text);
  }

  async closed(socket: number, reason: string): Promise<void> {
    this.loop.give({ kind: "closed", socket, reason });
  }

  async retry(): Promise<void> {
    this.loop.give({ kind: "retry" });
  }

  async network(online: boolean): Promise<void> {
    this.loop.give({ kind: "network", online });
  }

  /** Settles once the client the last `start` started has ended: closed, or by its error. */
  ended(): Promise<void> {
    return this.loop.ended();
  }
}

function unexpected(): Error {
  return new EmbeddedInvariantError("the core answered another call");
}

function pushed(): Error {
  return new EmbeddedInvariantError("the core pushes its effects; nothing polls for them");
}
