import type { EmbeddedWorker, WorkerRequest, WorkerResponse } from "../../src/browser/protocol";

type Answer = (request: WorkerRequest) => WorkerResponse | undefined;

type Listener =
  | [type: "message", callback: (event: { data: WorkerResponse }) => void]
  | [type: "error" | "messageerror", callback: (event: unknown) => void];

/** Answers every request at once: `init` with no local modules, a call with `undefined`. */
export const answered: Answer = (request) =>
  request.op === "init"
    ? { id: request.id, op: "result", result: false }
    : { id: request.id, op: "result" };

/** A page's worker port a test drives: it records every request and answers as told. */
export class FakeWorker implements EmbeddedWorker {
  readonly requests: WorkerRequest[] = [];
  terminated = false;
  private readonly messages = new Set<(event: { data: WorkerResponse }) => void>();
  private readonly failures = new Set<(event: unknown) => void>();

  constructor(private readonly answer: Answer = () => undefined) {}

  addEventListener(...args: Listener): void {
    const [type, callback] = args;
    if (type === "message") this.messages.add(callback);
    else this.failures.add(callback);
  }

  removeEventListener(...args: Listener): void {
    const [type, callback] = args;
    if (type === "message") this.messages.delete(callback);
    else this.failures.delete(callback);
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

  emit(
    ...args:
      | [type: "message", event: { data: WorkerResponse }]
      | [type: "error" | "messageerror", event: unknown]
  ): void {
    const [type, event] = args;
    if (type === "message") for (const callback of this.messages) callback(event);
    else for (const callback of this.failures) callback(event);
  }

  /** The requests of one op, in order. */
  of<Op extends WorkerRequest["op"]>(op: Op): Array<Extract<WorkerRequest, { op: Op }>> {
    return this.requests.filter(
      (request): request is Extract<WorkerRequest, { op: Op }> => request.op === op,
    );
  }
}
