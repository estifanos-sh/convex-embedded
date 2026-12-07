import { Signal } from "../lib/signal";
import { record, text } from "../lib/record";
import type { Invite } from "../storage/invite";
import type { Invited } from "../../../../docs/spec/sync/keys.yaml";

/**
 * The invite links this client presents ({@link Invited}): each a frame of the store's every
 * client carries, which the core frames at mint, in the run of the `keys.invite` call that drew
 * its seed and before the deployment answers it, so the share is presented within the user
 * activation that made the call. A frame met while a call of this client is outstanding is that
 * call's, presented at once; one met only after its call answered its token is presented then;
 * any other is let go, so a client that made no such call presents none.
 */
export class Invites {
  /** The links this client presents, each once. */
  readonly links = new Signal<string | undefined>(undefined);
  private readonly answered = new Set<string>();
  private readonly presented = new Set<string>();
  private asking = 0;

  /** A `keys.invite` call of this client began. */
  ask(): void {
    this.asking += 1;
  }

  /** That call settled, answering `result`: its token, where it holds one. */
  answer(result: unknown): void {
    this.asking -= 1;
    const token = text(record(result)?.token);
    if (token !== undefined && !this.presented.has(token)) this.answered.add(token);
    if (this.asking === 0) this.presented.clear();
  }

  /** The store framed `invite`. */
  frame(invite: Invite): void {
    if (this.answered.delete(invite.token)) this.links.write(invite.link);
    else if (this.asking > 0 && !this.presented.has(invite.token)) {
      this.presented.add(invite.token);
      this.links.write(invite.link);
    }
  }
}
