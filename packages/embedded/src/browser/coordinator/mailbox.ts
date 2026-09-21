import type { BroadcastChannelLike } from "./protocol";

/** One named channel to the other tabs; it listens only once someone reads from it. */
export class Mailbox<T> {
  private closed = false;
  private listening = false;
  private readonly listeners = new Set<(frame: unknown) => void>();
  private readonly onMessage = (event: { data: unknown }) => {
    for (const listener of this.listeners) listener(event.data);
  };

  constructor(
    readonly name: string,
    private readonly channel: BroadcastChannelLike,
  ) {}

  // A frame from another tab is decoded by its listener: the channel types only what it sends.
  on(listener: (frame: unknown) => void): () => void {
    if (!this.listening) {
      this.listening = true;
      this.channel.addEventListener("message", this.onMessage);
    }
    this.listeners.add(listener);
    return () => {
      this.listeners.delete(listener);
    };
  }

  send(message: T): void {
    if (!this.closed) this.channel.postMessage(message);
  }

  close(): void {
    if (this.closed) return;
    this.closed = true;
    this.listeners.clear();
    if (this.listening) this.channel.removeEventListener("message", this.onMessage);
    this.channel.close();
  }
}
