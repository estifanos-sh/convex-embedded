import { Signal } from "../lib/signal";
import { record, text } from "../lib/record";
import type { Invite } from "../storage/invite";
import type { Invited } from "../../../../docs/spec/sync/keys.yaml";

/**
 * The invite links this client presents ({@link Invited}): each a frame of the store's every
 * client carries, presented only once this client's own `keys.invite` call answered its token,
 * whichever of the two came first, so a client that made no such call presents none. A frame met
 * while no call of this client is outstanding, and matched by no answer, is let go.
 */
export class Invites {
  /** The links this client presents, each once. */
  readonly links = new Signal<string | undefined>(undefined);
  private readonly answered = new Set<string>();
  private readonly held = new Map<string, string>();
  private asking = 0;

  /** A `keys.invite` call of this client began. */
  ask(): void {
    this.asking += 1;
  }

  /** That call settled, answering `result`: its token, where it holds one. */
  answer(result: unknown): void {
    this.asking -= 1;
    const token = text(record(result)?.token);
    if (token !== undefined) {
      const link = this.held.get(token);
      if (link === undefined) this.answered.add(token);
      else {
        this.held.delete(token);
        this.links.write(link);
      }
    }
    if (this.asking === 0) this.held.clear();
  }

  /** The store framed `invite`. */
  frame(invite: Invite): void {
    if (this.answered.delete(invite.token)) this.links.write(invite.link);
    else if (this.asking > 0) this.held.set(invite.token, invite.link);
  }
}
