import type { EmbeddedAuthState } from "../runtime/client";
import type { RunnerSource } from "./lifecycle";
import { Ownership } from "./ownership";
import type { EmbeddedWorkerSource, RuntimeIdentity } from "./protocol";
import { WorkerRunner, type WorkerRunnerInit } from "./proxy";

declare const Worker:
  | undefined
  | (new (url: URL, options: { name?: string; type: "module" }) => EmbeddedWorkerSource);

const BROWSER_WORKER_INIT_TIMEOUT_MS = 15_000;

/**
 * The page's worker generations: each is a dedicated module worker opened as storage owner or
 * follower on the page's lock, told when the lock arrives, and closed with the lock when it ends.
 */
export class Workers implements RunnerSource {
  constructor(
    private readonly init: WorkerRunnerInit & { identity: RuntimeIdentity },
    private readonly auth: EmbeddedAuthState | undefined,
  ) {}

  open(): WorkerRunner {
    const ownership = new Ownership(this.init.identity);
    const runner = new WorkerRunner(
      new (dedicatedWorker())(new URL("./browser-embedded.mjs", import.meta.url), {
        name: "convex-embedded",
        type: "module",
      }),
      {
        ...this.init,
        initTimeoutMs: BROWSER_WORKER_INIT_TIMEOUT_MS,
        storageOwner: ownership.initial,
      },
      this.auth,
    );
    runner.closed.subscribe((error) => ownership.close(error));
    ownership.state.subscribe((state) => {
      if (state === "held") void runner.storage.owner.write().catch(() => runner.terminate());
      if (state === "released" && ownership.error !== undefined) runner.terminate();
    });
    void runner.initialized().catch(() => runner.terminate());
    return runner;
  }
}

export function dedicatedWorker(): Exclude<typeof Worker, undefined> {
  if (typeof Worker === "undefined") {
    throw new Error(
      "ConvexEmbeddedClient browser runtime requires Dedicated Worker support. This browser cannot run @estifanos-sh/convex-embedded/browser.",
    );
  }
  return Worker;
}
