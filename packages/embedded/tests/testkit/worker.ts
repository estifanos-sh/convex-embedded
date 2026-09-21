import type { EmbeddedWorker, WorkerRequest, WorkerResponse } from "../../src/browser/protocol";
import { forged } from "./value";

type Answer = (request: WorkerRequest) => WorkerResponse | undefined;

/** Answers every request at once: `init` with no local modules, a call with `undefined`. */
export const answered: Answer = (request) =>
  request.op === "init"
    ? { id: request.id, op: "result", result: false }
    : { id: request.id, op: "result" };

/** A page's worker port a test drives: it records every request and answers as told. */
export class FakeWorker implements EmbeddedWorker {
  readonly requests: WorkerRequest[] = [];
  terminated = false;
  private readonly listeners = new Map<string, Set<(event: never) => void>>();

  constructor(private readonly answer: Answer = () => undefined) {}

  addEventListener(type: string, callback: (event: never) => void): void {
    const set = this.listeners.get(type) ?? new Set();
    set.add(callback);
    this.listeners.set(type, set);
  }

  removeEventListener(type: string, callback: (event: never) => void): void {
    this.listeners.get(type)?.delete(callback);
  }

  postMessage(message: WorkerRequest): void {
    this.requests.push(message);
    const response = this.answer(message);
    if (response) queueMicrotask(() => this.emit("message", { data: response }));
  }

  start(): void {}

  terminate(): void {
    this.terminated = true;
  }

  close(): void {}

  emit(type: "error" | "message" | "messageerror", event: unknown): void {
    for (const callback of this.listeners.get(type) ?? []) callback(forged(event));
  }

  /** The requests of one op, in order. */
  of<Op extends WorkerRequest["op"]>(op: Op): Array<Extract<WorkerRequest, { op: Op }>> {
    return this.requests.filter(
      (request): request is Extract<WorkerRequest, { op: Op }> => request.op === op,
    );
  }
}
