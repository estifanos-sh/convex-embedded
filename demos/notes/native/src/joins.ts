import type { ConvexEmbeddedClient } from "@estifanos-sh/convex-embedded/native";

import { saying, type Failure, type Failures } from "../../lib/failure";
import { unlock } from "./keys";

import { Signal } from "../../lib/signal";

/**
 * The invite link this device last opened: `asked` while `keys.unlock` files the join with the
 * link's text, `opened` with the token the unlock answered, by which the app's row of the invite
 * is read, or `failed` with what to say.
 */
export type JoinState =
  | { readonly kind: "idle" }
  | { readonly kind: "asked"; readonly text: string }
  | { readonly kind: "opened"; readonly text: string; readonly token: string }
  | { readonly kind: "failed"; readonly text: string; readonly failure: Failure };

/**
 * Opening an invite link (docs/spec/sync/keys.yaml, Invited): the link's arrival is the event that
 * files the join, so whoever opened it keeps it and nobody else can join by it after. A link opened
 * again while its unlock runs, or once it answered, files nothing more.
 */
export class Joins {
  readonly state = new Signal<JoinState>({ kind: "idle" });

  constructor(
    private readonly client: ConvexEmbeddedClient,
    private readonly failures: Failures,
  ) {}

  open(text: string): void {
    const now = this.state.get();
    if (now.kind !== "idle" && now.kind !== "failed" && now.text === text) return;
    this.state.write({ kind: "asked", text });
    this.client.mutation(unlock, { value: text }).then(
      (answer) =>
        this.#settle(
          text,
          answer === null
            ? {
                kind: "failed",
                text,
                failure: saying("This isn’t an invite link. Open the whole link you were sent."),
              }
            : { kind: "opened", text, token: answer.token },
        ),
      (error: unknown) =>
        this.#settle(text, { kind: "failed", text, failure: this.#refusal(error) }),
    );
  }

  /** A refusal of an invite's unlock as the person reads it. */
  #refusal(error: unknown): Failure {
    switch (this.failures.code(error)) {
      case "EMBEDDED_UNHELD":
        return saying("You’re offline. Open the link again once you’re back online.");
      case "EMBEDDED_INVALID_ARGUMENT":
        return saying(
          "Someone else joined with this link, or it was turned off. Ask for a new one.",
        );
      default:
        return this.failures.decode(error);
    }
  }

  #settle(text: string, next: JoinState): void {
    const now = this.state.get();
    if (now.kind === "asked" && now.text === text) this.state.write(next);
  }
}
