import { execFile } from "node:child_process";
import { fileURLToPath } from "node:url";
import { promisify } from "node:util";

export const ROOT = fileURLToPath(new URL("../../../../", import.meta.url));

export interface Line {
  at: number;
  message: string;
}

/** The lines one device logged, in order, and the waits on a line still to come. */
export class Lines {
  readonly all: Line[] = [];
  private waits: Array<{ match: (line: Line) => boolean; resolve: (line: Line) => void }> = [];

  push(line: Line): void {
    this.all.push(line);
    const [met, open] = [
      this.waits.filter((w) => w.match(line)),
      this.waits.filter((w) => !w.match(line)),
    ];
    this.waits = open;
    for (const wait of met) wait.resolve(line);
  }

  /** The first line from `since` on that `match` accepts, once it is logged. */
  next(match: (line: Line) => boolean, since: number): Promise<Line> {
    const found = this.all.slice(since).find(match);
    if (found !== undefined) return Promise.resolve(found);
    return new Promise((resolve) => this.waits.push({ match, resolve }));
  }
}

/** A device the run drives: launched with steps, its lines read, ended. */
export interface Host {
  readonly name: string;
  readonly lines: Lines;
  launch(steps: string[]): Promise<void>;
  /** How long the first launch's passkey sheet took to answer, on a host that shows one. */
  readonly passkeyMs?: number;
  /** When that sheet's sign-up completed, on this machine's clock. */
  readonly signedUp?: number;
  /** Puts the times of the lines it logs next on this machine's clock, where its own drifts. */
  clock?(): Promise<void>;
  close(): Promise<void>;
}

/**
 * Runs `command` to its exit, its output answered. Never a synchronous call: the backend's log, the
 * relay, the tap and the hops are drained by this process's event loop, which a blocked call stops.
 */
export const exec = async (
  command: string,
  args: string[],
  options: { cwd?: string; env?: Record<string, string>; signal?: AbortSignal } = {},
): Promise<string> => {
  const ran = await promisify(execFile)(command, args, {
    cwd: options.cwd ?? ROOT,
    env: { ...process.env, ...options.env },
    maxBuffer: 1 << 28,
    signal: options.signal,
  });
  return ran.stdout;
};
