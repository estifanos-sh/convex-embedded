import { CURRENT_BROWSER_COORDINATION_CONTRACT_ID } from "./contract";
import type { BroadcastChannelLike, Frame, Message } from "./protocol";

/**
 * One named channel to the other workers of the scope. A peer listens only when it is given a
 * listener: a worker listens on the control channel and its pair, a leader on the door and each
 * follower's pair too, and a handle that only posts is closed in the task that opened it.
 */
export class Peer {
  private state: "open" | "closed" = "open";
  private readonly listener: ((event: { data: Frame }) => void) | undefined;

  constructor(
    private readonly channel: BroadcastChannelLike,
    listen?: { message(message: Message): void; foreign(): void },
  ) {
    if (listen === undefined) return;
    this.listener = ({ data }) => {
      if (this.state === "closed") return;
      if (data.coordinationId === CURRENT_BROWSER_COORDINATION_CONTRACT_ID) listen.message(data);
      else listen.foreign();
    };
    channel.addEventListener("message", this.listener);
  }

  send(message: Message): void {
    if (this.state === "open")
      this.channel.postMessage({
        ...message,
        coordinationId: CURRENT_BROWSER_COORDINATION_CONTRACT_ID,
      });
  }

  close(): void {
    if (this.state === "closed") return;
    this.state = "closed";
    if (this.listener) this.channel.removeEventListener("message", this.listener);
    this.channel.close();
  }
}
