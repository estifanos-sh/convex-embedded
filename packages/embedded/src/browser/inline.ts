import { EmbeddedError, EmbeddedInvariantError } from "../lib/error";
import type { BundleIdentity } from "../worker/identity";
import {
  serializeError,
  type EmbeddedWorker,
  type WorkerRequest,
  type WorkerResponse,
} from "../worker/protocol";
import { Coordinator, requiredChannels, requiredLockManager } from "./coordinator/runtime";
import type { Failover, Leader } from "../../../../docs/spec/runtime/tabs.yaml";

/**
 * A following page's coordinator, run in the page over a channel of its own: a page that does not
 * hold storage starts no worker ({@link Leader}), and its frames cross the channel as they would
 * cross a worker's, in order and cloned. It opens no store; the page that comes to hold storage
 * lets go of it and starts its worker ({@link Failover}).
 */
export class Inline implements EmbeddedWorker {
  private readonly channel = new MessageChannel();
  private coordinator: Coordinator | undefined;

  constructor(bundle: BundleIdentity) {
    const { port1 } = this.channel;
    const global = {
      close: () => port1.close(),
      postMessage: (response: WorkerResponse) => port1.postMessage(response),
    };
    port1.onmessage = ({ data }: MessageEvent<WorkerRequest>) => {
      try {
        this.coordinator = Coordinator.receive(
          this.coordinator,
          data,
          global,
          (init) =>
            new Coordinator(
              init,
              bundle,
              global,
              requiredLockManager(),
              requiredChannels(),
              Inline.refuse,
              Inline.refuse,
            ),
        );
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
    if (message.op === "depart" && this.coordinator !== undefined) this.coordinator.handle(message);
    else this.channel.port2.postMessage(message);
  }

  start(): void {
    this.channel.port2.start();
  }

  terminate(): void {
    this.channel.port2.close();
    if (this.coordinator === undefined) this.channel.port1.close();
    else this.coordinator.stop();
  }

  /** A following page opens no store and deletes none. */
  private static refuse(this: void): Promise<never> {
    return Promise.reject(
      new EmbeddedInvariantError("A following page's coordinator opens and deletes no store."),
    );
  }
}
