import { ConvexError } from "convex/values";

import { FAILED, UNSAID } from "./sentences.ts";

/**
 * What a failure shows: the app's own sentence for a refusal it names (`said`), or, for any other,
 * {@link UNSAID} with its typed code under Details (`unsaid`). A library's message is for
 * developers and never reaches the screen.
 */
export type Failure =
  | { readonly kind: "said"; readonly code: string | undefined; readonly message: string }
  | { readonly kind: "unsaid"; readonly code: string | undefined };

/** A submit: not sent, asked and not yet answered, or refused with its failure. */
export type Attempt =
  | { readonly kind: "idle" }
  | { readonly kind: "asked" }
  | { readonly kind: "failed"; readonly failure: Failure };

/** The line a failure shows. */
export function said(failure: Failure): string {
  return failure.kind === "said" ? failure.message : UNSAID;
}

/** What an alert titled for the failure says under it: its sentence, or the code it carries. */
export function detail(failure: Failure): string {
  return failure.kind === "said" ? failure.message : (failure.code ?? "No code");
}

/** A sentence the app says itself. */
export function saying(message: string): Failure {
  return { kind: "said", code: undefined, message };
}

/** A typed code as its failure: said where the app has copy for it, unsaid otherwise. */
export function refused(code: string | undefined): Failure {
  const message = code === undefined ? undefined : sentence(code);
  return message === undefined ? { kind: "unsaid", code } : { kind: "said", code, message };
}

/**
 * A thrown value read as the app shows it. Every refusal, the device's or the deployment's, is a
 * `ConvexError` whose data names its code (docs/spec/errors/codes.yaml, Typed).
 */
export class Failures {
  /**
   * A thrown value as its failure: the client's and the demo's own codes said in the app's copy,
   * a `ConvexError` thrown with a sentence said as written, and anything else unsaid with the
   * typed code it carries.
   */
  decode(error: unknown): Failure {
    if (!(error instanceof ConvexError)) return { kind: "unsaid", code: undefined };
    const data: unknown = error.data;
    return typeof data === "string" ? saying(data) : refused(this.code(error));
  }

  /** The code a refusal's data names, `undefined` for anything else thrown. */
  code(error: unknown): string | undefined {
    if (!(error instanceof ConvexError)) return undefined;
    const data: unknown = error.data;
    return typeof data === "object" &&
      data !== null &&
      "code" in data &&
      typeof data.code === "string"
      ? data.code
      : undefined;
  }

  /** A failure of `spaces.join`: a link already used or turned off (sync/keys.yaml, Invited). */
  joining(error: unknown): Failure {
    const failure = this.decode(error);
    switch (failure.code) {
      case "EMBEDDED_UNHELD":
        return {
          ...failure,
          kind: "said",
          message: "You’re offline. Join once you’re back online.",
        };
      case "EMBEDDED_INVALID_ARGUMENT":
      case "NOT_FOUND":
        return {
          ...failure,
          kind: "said",
          message: "This link was already used or turned off. Ask for a new one.",
        };
      default:
        return failure;
    }
  }

  /** A failure to mint an invite link: this device is not in the space's keyring (sync/keys.yaml, Invited). */
  sharing(error: unknown): Failure {
    const failure = this.decode(error);
    switch (failure.code) {
      case "EMBEDDED_UNHELD":
        return {
          ...failure,
          kind: "said",
          message: "You’re offline. Share a link once you’re back online.",
        };
      case "EMBEDDED_INVALID_ARGUMENT":
        return {
          ...failure,
          kind: "said",
          message:
            "This device doesn’t hold this space’s keys yet, so it can’t make an invite link.",
        };
      default:
        return failure;
    }
  }

  /** A failure to remove a member: a device that joined by link verifies who invited it first (sync/keys.yaml, Trusted). */
  removing(error: unknown): Failure {
    const failure = this.decode(error);
    return failure.code === "EMBEDDED_UNHELD"
      ? {
          ...failure,
          kind: "said",
          message:
            "This device can’t remove them yet. If you joined by a link, verify the person who invited you first. If you’re offline, try again once you’re online.",
        }
      : failure;
  }

  /**
   * A failure of `keys.unlock` opening an invite link: one spent, voided, or for a space that
   * already admits the account (sync/keys.yaml, Unlock).
   */
  opening(error: unknown): Failure {
    switch (this.code(error)) {
      case "EMBEDDED_UNHELD":
        return saying("You’re offline. Open the link again once you’re back online.");
      case "EMBEDDED_INVALID_ARGUMENT":
        return saying("This link was already used or turned off, or you’re already in this space.");
      default:
        return this.decode(error);
    }
  }

  /** A failure of `keys.unlock`: a code matching no unused link or recovery code (sync/keys.yaml, Codes). */
  unlocking(error: unknown): Failure {
    const failure = this.decode(error);
    return failure.code === "EMBEDDED_INVALID_ARGUMENT"
      ? saying("That code doesn’t match an unused code for this account. Check it and try again.")
      : failure;
  }
}

/** The app's refusal codes and the client's, said as the person reads them. */
function sentence(code: string): string | undefined {
  return Object.hasOwn(FAILED, code) ? FAILED[code] : undefined;
}
