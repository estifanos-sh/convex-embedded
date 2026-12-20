import { execFile } from "node:child_process";
import { fileURLToPath } from "node:url";
import { promisify } from "node:util";

export const ROOT = fileURLToPath(new URL("../../../../", import.meta.url));

/**
 * Runs `command` to its exit, its output answered. Never a synchronous call: the backend's log is
 * drained by this process's event loop, which a blocked call stops.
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
