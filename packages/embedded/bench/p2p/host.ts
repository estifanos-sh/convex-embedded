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

/**
 * When a simulator's `log` logged a line, from its timestamp (`2026-12-16 07:28:26.926412-0800`,
 * as `log stream`'s default style starts a line and its ndjson style's `timestamp` holds it), or
 * undefined for any other text: its own offset, never this process's time zone.
 */
export const logged = (text: string): number | undefined => {
  const parts = /^(\S+) (\d\d:\d\d:\d\d)\.(\d+)([+-]\d\d)(\d\d)(?:\s|$)/.exec(text);
  if (parts === null) return undefined;
  const [, day, time, fraction, hours, minutes] = parts;
  const at = Date.parse(`${day}T${time}${hours}:${minutes}`) + Number(`0.${fraction}`) * 1000;
  return Number.isNaN(at) ? undefined : at;
};

/** A first launch's sign-up through the system passkey sheet. */
export interface SignedUp {
  /** When the sheet's sign-up completed, on this machine's clock. */
  at: number;
  /** How long the first launch's passkey sheet took to answer. */
  passkeyMs: number;
}

/** A device the run drives: launched with steps, its lines read, ended. */
export interface Host {
  readonly name: string;
  readonly lines: Lines;
  launch(steps: string[]): Promise<void>;
  /** The first launch's sign-up through the passkey sheet, on a host that shows one. */
  readonly signedUp?: SignedUp;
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
