import { EmbeddedError, EmbeddedInvariantError } from "../lib/error";
import type { BundleIdentity } from "../worker/identity";
import {
  serializeError,
  type EmbeddedWorker,
  type WorkerRequest,
  type WorkerResponse,
} from "../worker/protocol";
import type { LockManagerLike } from "./coordinator/protocol";
import { Coordinator, type Channels } from "./coordinator/runtime";
import type { Failover, Leader, Leave } from "../../../../docs/spec/runtime/tabs.yaml";

/**
 * A following page's coordinator, run in the page over a channel of its own: a page that does not
 * hold storage starts no worker ({@link Leader}), and its frames cross the channel as they would
 * cross a worker's, in order and cloned. Its locks and channels are its page's, so the page's
 * death ends them ({@link Leave}). It opens no store; the page that comes to hold storage lets go
 * of it and starts its worker ({@link Failover}).
 */
export class Inline implements EmbeddedWorker {
  private readonly channel = new MessageChannel();
  private state: { kind: "unopened" } | { kind: "opened"; coordinator: Coordinator } = {
    kind: "unopened",
  };

  constructor(bundle: BundleIdentity, locks: LockManagerLike, channels: Channels) {
    const { port1 } = this.channel;
    const global = {
      close: () => port1.close(),
      postMessage: (response: WorkerResponse) => port1.postMessage(response),
    };
    port1.onmessage = ({ data }: MessageEvent<WorkerRequest>) => {
      try {
        const opened = Coordinator.receive(
          this.state.kind === "opened" ? this.state.coordinator : undefined,
          data,
          global,
          (init) =>
            new Coordinator(init, bundle, global, locks, channels, Inline.refuse, Inline.refuse),
        );
        if (opened !== undefined) this.state = { kind: "opened", coordinator: opened };
      } catch (error) {
        const typed =
          error instanceof EmbeddedError
            ? error
            : new EmbeddedError("EMBEDDED_RUNTIME", "A following page's coordinator failed.", {
                cause: error,
              });
        global.postMessage({ error: serializeError(typed), op: "terminal" });
      }
    };
  }

  addEventListener(type: "message", callback: (event: { data: WorkerResponse }) => void): void;
  addEventListener(type: "error" | "messageerror", callback: (event: unknown) => void): void;
  addEventListener(
    type: "message" | "error" | "messageerror",
    callback: (event: MessageEvent<WorkerResponse>) => void,
  ): void {
    if (type !== "error") this.channel.port2.addEventListener(type, callback);
  }

  removeEventListener(type: "message", callback: (event: { data: WorkerResponse }) => void): void;
  removeEventListener(type: "error" | "messageerror", callback: (event: unknown) => void): void;
  removeEventListener(
    type: "message" | "error" | "messageerror",
    callback: (event: MessageEvent<WorkerResponse>) => void,
  ): void {
    if (type !== "error") this.channel.port2.removeEventListener(type, callback);
  }

  /**
   * A departing page's coordinator leaves in this task, for a page frozen right after it posts
   * never runs the channel's delivery and its lock would stay held ({@link Leave}).
   */
  postMessage(message: WorkerRequest): void {
    if (message.op === "depart" && this.state.kind === "opened")
      this.state.coordinator.handle(message);
    else this.channel.port2.postMessage(message);
  }

  start(): void {
    this.channel.port2.start();
  }

  terminate(): void {
    this.channel.port2.close();
    if (this.state.kind === "opened") this.state.coordinator.stop();
    else this.channel.port1.close();
  }

  /** A following page opens no store and deletes none. */
  private static refuse(this: void): Promise<never> {
    return Promise.reject(
      new EmbeddedInvariantError("A following page's coordinator opens and deletes no store."),
    );
  }
}
