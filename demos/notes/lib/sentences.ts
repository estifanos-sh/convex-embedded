/**
 * The notes apps' one copy of what a typed code says: a failure a call or read met (`FAILED`),
 * and why the deployment refused a write it kept as a `rejected` revision (`REFUSED`). The web and
 * React Native apps read it here; `tools/generate.ts` writes it into the Swift and Android apps
 * (`Sentences.swift`, `Sentences.kt`), so every platform says the same thing for the same code.
 */

/** The line of a failure whose code no entry names. */
export const UNSAID = "That didn’t work";

/** Each code a call or read can fail with, the app's and the client's, as the person reads it. */
export const FAILED: Readonly<Record<string, string>> = {
  LOCKED: "This page is locked.",
  FORBIDDEN: "Your role in this space doesn’t allow that.",
  NOT_FOUND: "It’s no longer here.",
  ALREADY_MEMBER: "They’re already a member.",
  LAST_OWNER: "A space keeps at least one owner.",
  INVALID_TAG: "A tag is 1 to 32 characters.",
  INVALID_NAME: "Type a name.",
  INVALID_CODE: "That link couldn’t be made. Try again.",
  INVALID_TOKEN: "That link isn’t valid. Open the whole link you were sent.",
  UNAUTHENTICATED: "Sign in again to continue.",
  MOVED: "Someone changed that block first.",
  CYCLE: "A block can’t move under itself.",
  FULL: "This already holds as many blocks as it can.",
  LARGE: "That’s more than one change can hold.",
  EMBEDDED_UNHELD: "You’re offline. Try again once you’re back online.",
  EMBEDDED_OFFLINE: "This needs the internet. Try again once you’re back online.",
  EMBEDDED_STORAGE: "What this device keeps couldn’t be opened. Close the app and open it again.",
  EMBEDDED_REJECTED: "The server checked it again when it arrived and turned it down.",
  EMBEDDED_INADMISSIBLE: "It was larger than one save can hold.",
  EMBEDDED_REPLAY_RECLAIMED: "It waited offline longer than the server keeps its place.",
  EMBEDDED_PROTOCOL_MISMATCH:
    "This app and its server are on different versions. Update the app to keep saving.",
};

/**
 * What a call the deployment refused was, by its path or else its module, as "Your <it> wasn’t
 * saved" names it; `CALLED_OTHER` where neither has an entry.
 */
export const CALLED: Readonly<Record<string, string>> = {
  "pages:create": "new page",
  pages: "page change",
  blocks: "edit",
  comments: "comment",
  files: "file",
  invites: "invite",
  members: "change to who’s in a space",
  spaces: "change to a space",
  rev: "change to a page’s history",
};

/** What a refused call was where `CALLED` names neither its path nor its module. */
export const CALLED_OTHER = "change";

/** Why the deployment refused a write whose code no entry of `REFUSED` names. */
export const REFUSED_OTHER = "The server didn’t accept it.";

/** Why the deployment refused a write, by the handler's own code or the refusal's. */
export const REFUSED: Readonly<Record<string, string>> = {
  LOCKED: "Someone locked the page before it arrived.",
  MOVED: "Someone moved or changed this block first.",
  FORBIDDEN: "You could no longer edit this space when it arrived.",
  NOT_FOUND: "What it changed was deleted on another device first.",
  NOT_TRASHED: "The page was restored before your delete reached the server, so it’s back.",
  CYCLE: "Another move got there first, and this one would have put a page inside itself.",
  INVALID_TAG: "A tag is 1 to 32 characters, so the server didn’t keep this one.",
  FULL: "It already held as many blocks as it can when this arrived.",
  LARGE: "It was more than one change can hold when it arrived.",
  UNAUTHENTICATED:
    "You were signed out before it reached the server. Sign in, then make the change again.",
  EMBEDDED_INADMISSIBLE: "It was larger than one save can hold.",
  EMBEDDED_REPLAY_RECLAIMED: "It waited offline longer than the server keeps its place.",
  EMBEDDED_PROTOCOL_MISMATCH:
    "This app and its server were on different versions. Update the app, then try this edit again.",
};
