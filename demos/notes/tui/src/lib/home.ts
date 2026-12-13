import { homedir } from "node:os";
import { join } from "node:path";

/**
 * Where this machine keeps the notes app: the store and the signed-in session, in the user's data
 * directory (`$XDG_DATA_HOME`, `~/.local/share`, or Application Support on macOS), or in
 * `$NOTES_HOME`, which runs a second client of its own beside the first.
 */
export class Home {
  readonly dir: string;

  constructor(env: Record<string, string | undefined>) {
    const data =
      env.XDG_DATA_HOME ??
      (process.platform === "darwin"
        ? join(homedir(), "Library", "Application Support")
        : join(homedir(), ".local", "share"));
    this.dir = env.NOTES_HOME ?? join(data, "convex-embedded-notes");
  }

  /** The store's file, in a directory of its own, since its segments and slots sit beside it. */
  get store(): string {
    return join(this.dir, "store", "notes");
  }

  get session(): string {
    return join(this.dir, "session.json");
  }
}
