import { EmbeddedError } from "@estifanos-sh/convex-embedded/native";
import { ConvexError } from "convex/values";

/** What a screen says of a failure: the deployment's code, or the typed code's own message. */
export function said(error: unknown): string {
  if (error instanceof ConvexError) {
    const data: unknown = error.data;
    if (typeof data === "object" && data !== null && "code" in data) {
      switch (data.code) {
        case "NOT_FOUND":
          return "It is no longer there.";
        case "FORBIDDEN":
          return "Your role in this space does not allow that.";
        case "ALREADY_MEMBER":
          return "They are already a member.";
        case "LAST_OWNER":
          return "A space keeps at least one owner.";
        case "HOME":
          return "A space's home page stays out of the trash.";
        case "LOCKED":
          return "The page is locked.";
        case "UNAUTHENTICATED":
          return "Sign in again to continue.";
        default:
          if (typeof data.code === "string") return data.code;
      }
    }
  }
  if (error instanceof EmbeddedError) {
    switch (error.code) {
      case "EMBEDDED_PENDING":
        return "Waiting for the deployment: connect to finish this.";
      default:
        return error.message;
    }
  }
  return error instanceof Error ? error.message : String(error);
}

/** What a screen says of a code `keys.unlock` refused: one it cannot read is not a code at all. */
export function saidOfCode(error: unknown): string {
  return error instanceof EmbeddedError && error.code === "EMBEDDED_INVALID_ARGUMENT"
    ? "That code was not recognised."
    : said(error);
}

/** Whether `error` is a sealed read waiting on a key this device does not hold yet. */
export function decodePending(error: unknown): EmbeddedError | undefined {
  return error instanceof EmbeddedError && error.code === "EMBEDDED_PENDING" ? error : undefined;
}

/** Whether `error` is a sealed value that failed to verify. */
export function decodeForged(error: unknown): EmbeddedError | undefined {
  return error instanceof EmbeddedError && error.code === "EMBEDDED_SEALED" ? error : undefined;
}
