import { EmbeddedError } from "@estifanos-sh/convex-embedded/native";
import { ConvexError } from "convex/values";

/**
 * What a failure shows: the app's own sentence for a refusal it names (`said`), or, for any other,
 * "That didn't work" with its typed code under Details (`unsaid`). A library's message is never
 * shown.
 */
export type Failure =
  | { readonly kind: "said"; readonly code: string | undefined; readonly message: string }
  | { readonly kind: "unsaid"; readonly code: string | undefined };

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

/**
 * A thrown value as its failure: the demo's own `ConvexError` codes said in its copy, a
 * `ConvexError` thrown with a sentence said as written, and anything else unsaid with the typed
 * code it carries.
 */
export function decodeFailure(error: unknown): Failure {
  if (error instanceof EmbeddedError) return refused(error.code);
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

/** A typed code as its failure: said where the app has copy for it, unsaid otherwise. */
export function refused(code: string | undefined): Failure {
  const message = code === undefined ? undefined : sentence(code);
  return message === undefined ? { kind: "unsaid", code } : { kind: "said", code, message };
}

/** A failure of `keys.unlock`: a code it doesn't take is one for another account, or mistyped. */
export function unlocking(error: unknown): Failure {
  const failure = decodeFailure(error);
  return failure.code === "EMBEDDED_INVALID_ARGUMENT"
    ? {
        kind: "said",
        code: failure.code,
        message: "That code isn’t for this account. Check it and try again.",
      }
    : failure;
}

/** The app's refusal codes, said as the person reads them (the web app's and Swift's copy). */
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
    case "HOME":
      return "A space’s home page can’t be trashed.";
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

/** Whether `error` is a sealed read waiting on a key this device does not hold yet. */
export function decodeUnheld(error: unknown): EmbeddedError | undefined {
  return error instanceof EmbeddedError && error.code === "EMBEDDED_UNHELD" ? error : undefined;
}

/**
 * Whether `error` is the device's own store refusing, such as its key's Keychain slot at the open:
 * the open does not run again until the app does, so trying the read again answers it again.
 */
export function decodeStorage(error: unknown): EmbeddedError | undefined {
  return error instanceof EmbeddedError && error.code === "EMBEDDED_STORAGE" ? error : undefined;
}

/** Whether `error` is a sealed value that failed to verify. */
export function decodeForged(error: unknown): EmbeddedError | undefined {
  return error instanceof EmbeddedError && error.code === "EMBEDDED_SEALED" ? error : undefined;
}
