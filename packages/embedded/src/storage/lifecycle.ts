import { EmbeddedInvariantError } from "../lib/error";
import type { Performer } from "./performer";
import type { Receivers } from "../../../../docs/spec/runtime/port.yaml";
import type { Store } from "../../../../docs/spec/runtime/calls.yaml";

/** {@link Receivers} {@link Store} */
export class Lifecycle {
  constructor(private readonly loop: Performer) {}

  /** {@link Receivers} {@link Store} */
  async flush(): Promise<void> {
    await this.loop.ask({ kind: "flush" });
  }

  /** {@link Receivers} {@link Store} */
  async fence(floor: string | undefined, leader: string): Promise<string> {
    const answer = await this.loop.ask(
      floor === undefined ? { kind: "fence", leader } : { kind: "fence", floor, leader },
    );
    if (answer.kind !== "fenced") {
      throw new EmbeddedInvariantError("the core answered another call");
    }
    return answer.fence;
  }

  /** {@link Receivers} {@link Store} */
  async reset(): Promise<void> {
    await this.loop.ask({ kind: "reset" });
  }
}
