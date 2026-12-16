import type { ConvexReactClient } from "convex/react";

import { unlock } from "../convex/_embedded/keys.ts";
import type { Failure, Failures } from "./failure.ts";
import { NOT_AN_INVITE } from "./invite.ts";
import { Signal } from "./signal.ts";

/**
 * The invite link this device last opened: `asked` while `keys.unlock` files the join with the
 * link's text, `opened` with the token the unlock answered, by which the app's row of the invite
 * is read, or `failed` with what to say.
 */
export type JoinState =
  | { readonly kind: "idle" }
  | { readonly kind: "asked"; readonly text: string; readonly serial: number }
  | { readonly kind: "opened"; readonly text: string; readonly token: string }
  | { readonly kind: "failed"; readonly text: string; readonly failure: Failure };

/**
 * Opening an invite link (docs/spec/sync/keys.yaml, Invited): opening it is the event that files
 * the join, so whoever opened it keeps it and nobody else can join by it after. A link opened
 * again while its unlock runs, or once it answered, files nothing more. Each opening is numbered,
 * and only its own answer settles it: an earlier opening of the same link answers nothing.
 */
export class Joins {
  readonly state = new Signal<JoinState>({ kind: "idle" });
  #serial = 0;

  constructor(
    private readonly client: ConvexReactClient,
    private readonly failures: Failures,
  ) {}

  /** What this device's last opening says of the link whose text is `text`: idle if another's. */
  of(text: string): JoinState {
    const now = this.state.get();
    return now.kind !== "idle" && now.text === text ? now : { kind: "idle" };
  }

  /** Opens the invite whose text is `text`, the part of its link after `#`. */
  open(text: string): void {
    const now = this.of(text);
    if (now.kind === "asked" || now.kind === "opened") return;
    const serial = ++this.#serial;
    this.state.write({ kind: "asked", text, serial });
    this.client.mutation(unlock, { value: text }).then(
      (answer) =>
        this.#settle(
          serial,
          answer === null
            ? { kind: "failed", text, failure: NOT_AN_INVITE }
            : { kind: "opened", text, token: answer.token },
        ),
      (error: unknown) =>
        this.#settle(serial, { kind: "failed", text, failure: this.failures.opening(error) }),
    );
  }

  #settle(serial: number, next: JoinState): void {
    const now = this.state.get();
    if (now.kind === "asked" && now.serial === serial) this.state.write(next);
  }
}
