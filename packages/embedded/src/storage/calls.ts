import { EmbeddedError } from "../lib/error";
import type { CallRequest, CoreAnswer, Failure, Logged, Span, Stand } from "./call";
import type { Host } from "./host";
import type { Transition } from "../lib/transition";
import { decodeIdentity } from "./shape";
import type { Performer } from "./performer";
import type { StoreReads } from "./reads";
import type { CallSurface, Grant } from "./types";
import type { Receivers } from "../../../../docs/spec/runtime/port.yaml";
import type { Call } from "../../../../docs/spec/runtime/calls.yaml";

/** {@link Receivers} {@link Call} */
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

  async call(
    request: CallRequest,
    signal?: AbortSignal,
    told?: (answer: CoreAnswer, transition: Transition) => void,
    taken?: (transition: Transition) => void,
  ): Promise<CoreAnswer> {
    if (signal?.aborted === true) throw signal.reason;
    const { call, answered } = this.loop.open({ kind: "call", request }, told, taken);
    if (signal === undefined) return answered;
    return await new Promise<CoreAnswer>((resolve, reject) => {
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
    return this.host.enters.on(listener);
  }

  faulted(listener: (span: string, failure: Failure) => void): () => void {
    return this.host.faults.on(listener);
  }

  spanned(listener: (span: Span) => void): () => void {
    return this.host.spans.on(listener);
  }

  logged(listener: (provider: number | undefined, logged: Logged) => void): () => void {
    return this.host.logs.on(listener);
  }

  ended(listener: (error: Error) => void): () => void {
    return this.host.ended(listener);
  }

  async stood(stand: Stand): Promise<Grant & { serves: boolean }> {
    const { serves, moves, identity } = await this.reads.one({ kind: "stand", stand }, "stood");
    return { serves, moves, identity: decodeIdentity(identity) };
  }

  static left(): EmbeddedError {
    return new EmbeddedError(
      "EMBEDDED_RUNTIME",
      "The store moved to another identity partition while this work ran; it was not applied.",
    );
  }
}
