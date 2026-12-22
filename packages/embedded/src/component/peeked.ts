import type { Members } from "../../../../docs/spec/sync/peers.yaml";

/** {@link Members} */
export class Peeked<T> {
  #next: { kind: "unread" } | { kind: "read"; value: T | undefined } = { kind: "unread" };

  constructor(private readonly stream: AsyncIterator<T>) {}

  async peek(): Promise<T | undefined> {
    if (this.#next.kind === "unread") {
      const step = await this.stream.next();
      this.#next = { kind: "read", value: step.done === true ? undefined : step.value };
    }
    return this.#next.value;
  }

  take(): void {
    this.#next = { kind: "unread" };
  }

  async close(): Promise<void> {
    await this.stream.return?.();
  }
}
