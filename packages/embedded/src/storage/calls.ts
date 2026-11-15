import { EmbeddedError } from "../lib/error";
import type { CallRequest, CoreAnswer, Logged, Stand } from "./call";
import type { Host } from "./host";
import { decodeIdentity } from "./shape";
import type { Performer, Told } from "./performer";
import type { StoreReads } from "./reads";
import type { CallSurface, Grant } from "./types";

/**
 * The application's calls over a host's loop (`crates/kernel/src/dispatch.rs`): the core waits
 * until the store stands where each call needs it and runs its handler, and its answer is the
 * call's. A call the core refuses because the store began to close rejects with its typed error.
 */
export class CoreCalls implements CallSurface {
  constructor(
    private readonly loop: Performer,
    private readonly reads: StoreReads,
    private readonly host: Host,
  ) {}

  get handed(): number | undefined {
    return this.loop.handed;
  }

  set handed(landed: number | undefined) {
    this.loop.handed = landed;
  }

  async call(request: CallRequest, signal?: AbortSignal): Promise<CoreAnswer> {
    return (await this.answer(request, signal)).answer;
  }

  async answer(request: CallRequest, signal?: AbortSignal): Promise<Told> {
    if (signal?.aborted === true) throw signal.reason;
    const { call, answered } = this.loop.open({ kind: "call", request });
    if (signal === undefined) return answered;
    return await new Promise<Told>((resolve, reject) => {
      const abandoned = () => {
        this.loop.give({ kind: "abandon", call });
        reject(signal.reason);
      };
      signal.addEventListener("abort", abandoned, { once: true });
      answered.then(
        (answer) => {
          signal.removeEventListener("abort", abandoned);
          resolve(answer);
        },
        (error: unknown) => {
          signal.removeEventListener("abort", abandoned);
          reject(error);
        },
      );
    });
  }

  entered(listener: (key: string) => void): () => void {
    return this.host.entered(listener);
  }

  faulted(listener: (span: string, error: string) => void): () => void {
    return this.host.faulted(listener);
  }

  logged(listener: (provider: number | undefined, logged: Logged) => void): () => void {
    return this.host.logged(listener);
  }

  ended(listener: (error: Error) => void): () => void {
    return this.host.ended(listener);
  }

  async stood(stand: Stand): Promise<Grant & { serves: boolean }> {
    const { serves, moves, identity } = await this.reads.one({ kind: "stand", stand }, "standing");
    return { serves, moves, identity: decodeIdentity(identity) };
  }

  static left(): EmbeddedError {
    return new EmbeddedError(
      "EMBEDDED_RUNTIME",
      "The store moved to another identity partition while this work ran; it was not applied.",
    );
  }
}
