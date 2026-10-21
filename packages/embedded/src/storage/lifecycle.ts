import { EmbeddedInvariantError } from "../lib/error";
import type { Performer } from "./performer";

/** The store's own calls over a host's loop: each one input, answered by the core. */
export class Lifecycle {
  constructor(private readonly loop: Performer) {}

  /** Answers once every commit before it is synced. */
  async flush(): Promise<void> {
    await this.loop.ask({ kind: "flush" });
  }

  /** Writes the next fence of `leader`'s term, past `floor` when the stored one is not. */
  async fence(floor: string | undefined, leader: string): Promise<string> {
    const answer = await this.loop.ask(
      floor === undefined ? { kind: "fence", leader } : { kind: "fence", floor, leader },
    );
    if (answer.kind !== "fenced") {
      throw new EmbeddedInvariantError("the core answered another call");
    }
    return answer.fence;
  }

  /** Deletes the active partition's data and mints it a new replica. */
  async reset(): Promise<void> {
    await this.loop.ask({ kind: "reset" });
  }
}
