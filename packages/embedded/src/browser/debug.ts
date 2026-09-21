import type { WorkerResponse } from "./protocol";

export type DebugFrame = Extract<WorkerResponse, { op: "debug" }>;

/** The worker's debug phases: each goes to `post` as one `debug` frame; without a post, nowhere. */
export class Debug {
  constructor(private readonly post?: (frame: DebugFrame) => void) {}

  write(phase: string, detail?: unknown): void {
    this.post?.({ detail, op: "debug", phase });
  }

  error(phase: string, error: unknown): void {
    this.write(
      phase,
      error instanceof Error
        ? { message: error.message, name: error.name, stack: error.stack }
        : String(error),
    );
  }
}
