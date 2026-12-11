import { Signal } from "../lib/signal";
import { record, text } from "../lib/record";
import type { Invite } from "../storage/invite";
import type { Invited } from "../../../../docs/spec/sync/keys.yaml";
import type { Presented } from "../../../../docs/spec/runtime/client.yaml";

/** {@link Presented} {@link Invited} */
export class Invites {
  /** {@link Presented} */
  readonly links = new Signal<string | undefined>(undefined);
  private readonly answered = new Set<string>();
  private readonly presented = new Set<string>();
  private asking = 0;

  /** {@link Presented} */
  ask(): void {
    this.asking += 1;
  }

  /** {@link Presented} */
  answer(result: unknown): void {
    this.asking -= 1;
    const token = text(record(result)?.token);
    if (token !== undefined && !this.presented.has(token)) this.answered.add(token);
    if (this.asking === 0) this.presented.clear();
  }

  /** {@link Presented} */
  frame(invite: Invite): void {
    if (this.answered.delete(invite.token)) this.links.write(invite.link);
    else if (this.asking > 0 && !this.presented.has(invite.token)) {
      this.presented.add(invite.token);
      this.links.write(invite.link);
    }
  }
}
