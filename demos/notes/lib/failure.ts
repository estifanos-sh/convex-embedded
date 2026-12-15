import { ConvexError } from "convex/values";

/**
 * What a failure shows: the app's own sentence for a refusal it names (`said`), or, for any other,
 * "That didn’t work" with its typed code under Details (`unsaid`). A library's message is for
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
  return failure.kind === "said" ? failure.message : "That didn’t work";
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

/** The client's own error class, whose `code` is a lexicon code (`EMBEDDED_*`). */
export type Embedded = abstract new (...args: never[]) => { readonly code: string };

/**
 * A thrown value read as the app shows it. Built once by each app's composition root over its
 * host's `EmbeddedError`, which only the host's entrypoint exports.
 */
export class Failures {
  readonly #embedded: Embedded;

  constructor(embedded: Embedded) {
    this.#embedded = embedded;
  }

  /**
   * A thrown value as its failure: the client's and the demo's own codes said in the app's copy,
   * a `ConvexError` thrown with a sentence said as written, and anything else unsaid with the
   * typed code it carries.
   */
  decode(error: unknown): Failure {
    if (error instanceof this.#embedded) return refused(error.code);
    if (error instanceof ConvexError) {
      const data: unknown = error.data;
      if (typeof data === "string") return saying(data);
      return refused(
        typeof data === "object" && data !== null && "code" in data && typeof data.code === "string"
          ? data.code
          : undefined,
      );
    }
    return { kind: "unsaid", code: undefined };
  }

  /** The lexicon code of a client refusal, `undefined` for anything else thrown. */
  code(error: unknown): string | undefined {
    return error instanceof this.#embedded ? error.code : undefined;
  }

  /** A failure of `spaces.join`: a link someone else used or turned off reads as gone. */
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
          message: "Someone else joined with this link, or it was turned off. Ask for a new one.",
        };
      default:
        return failure;
    }
  }

  /** A failure to mint an invite link: a space with no keys of its own takes none. */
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
            "This space has no keys of its own yet, so it can’t take an invite link. Spaces you make with New space can.",
        };
      default:
        return failure;
    }
  }

  /** A failure of `keys.unlock`: a code it doesn't take is one for another account, or mistyped. */
  unlocking(error: unknown): Failure {
    const failure = this.decode(error);
    return failure.code === "EMBEDDED_INVALID_ARGUMENT"
      ? saying("That code isn’t for this account. Check it and try again.")
      : failure;
  }
}

/** Whether a failure is the device waiting on a key it does not hold (sealed.yaml, Unkeyed). */
export function unheld(failure: Failure): boolean {
  return failure.code === "EMBEDDED_UNHELD";
}

/** The app's refusal codes and the client's, said as the person reads them. */
function sentence(code: string): string | undefined {
  switch (code) {
    case "LOCKED":
      return "This page is locked.";
    case "FORBIDDEN":
      return "Your role in this space doesn’t allow that.";
    case "NOT_FOUND":
      return "It’s no longer here.";
    case "ALREADY_MEMBER":
      return "They’re already a member.";
    case "LAST_OWNER":
      return "A space keeps at least one owner.";
    case "INVALID_TAG":
      return "A tag is 1 to 32 characters.";
    case "INVALID_NAME":
      return "Type a name.";
    case "INVALID_CODE":
      return "That link couldn’t be made. Try again.";
    case "UNAUTHENTICATED":
      return "Sign in again to continue.";
    case "MOVED":
      return "Someone changed that block first.";
    case "CYCLE":
      return "A block can’t move under itself.";
    case "EMBEDDED_UNHELD":
      return "You’re offline. Try again once you’re back online.";
    case "EMBEDDED_OFFLINE":
      return "This needs the internet. Try again once you’re back online.";
    case "INVALID_TOKEN":
      return "That link isn’t valid. Open the whole link you were sent.";
    case "EMBEDDED_STORAGE":
      return "What this device keeps couldn’t be opened. Close the app and open it again.";
    case "EMBEDDED_REJECTED":
      return "The server checked it again when it arrived and turned it down.";
    case "EMBEDDED_INADMISSIBLE":
      return "It was larger than one save can hold.";
    case "EMBEDDED_REPLAY_RECLAIMED":
      return "It waited offline longer than the server keeps its place.";
    default:
      return undefined;
  }
}
