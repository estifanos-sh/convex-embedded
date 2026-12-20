import { CURRENT_BROWSER_COORDINATION_CONTRACT_ID } from "./contract";
import { RELEASE } from "../../contract/wire";
import type { BroadcastChannelLike, Frame, Message } from "./protocol";
import type { Knocked } from "../../../../../docs/spec/runtime/browser.yaml";
import type { Build } from "../../../../../docs/spec/runtime/tabs.yaml";

/** {@link Knocked} {@link Build} */
export class Peer {
  private state: "open" | "closed" = "open";
  private readonly listener: ((event: { data: Frame }) => void) | undefined;

  constructor(
    private readonly channel: BroadcastChannelLike,
    listen?: { message(message: Message): void; foreign(frame: Frame): void },
  ) {
    if (listen === undefined) return;
    this.listener = ({ data }) => {
      if (this.state === "closed") return;
      if (data.coordinationId === CURRENT_BROWSER_COORDINATION_CONTRACT_ID) listen.message(data);
      else listen.foreign(data);
    };
    channel.addEventListener("message", this.listener);
  }

  send(message: Message): void {
    if (this.state === "open")
      this.channel.postMessage({
        ...message,
        coordinationId: CURRENT_BROWSER_COORDINATION_CONTRACT_ID,
        release: RELEASE,
      });
  }

  close(): void {
    if (this.state === "closed") return;
    this.state = "closed";
    if (this.listener) this.channel.removeEventListener("message", this.listener);
    this.channel.close();
  }
}
