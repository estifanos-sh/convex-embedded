import workerUrl from "../paged-worker.ts?worker&url";

export interface PagedMemory {
  readonly initialKiB: number;
  readonly maximumKiB: number;
  readonly committedKiB: number;
  readonly largestString: number;
}

export class PagedWorkers {
  private readonly NativeWorker = globalThis.Worker;
  private readonly replacement: typeof Worker;
  private readonly workers = new Set<Worker>();
  private readonly samples: PagedMemory[] = [];
  private state: "open" | "closed" = "open";

  constructor() {
    const scope = Object.freeze({ probe: this });
    this.replacement = class extends this.NativeWorker {
      constructor(url: string | URL, options?: WorkerOptions) {
        const instrument = String(url).includes("browser-embedded");
        super(instrument ? new URL(workerUrl, import.meta.url) : url, options);
        if (instrument) scope.probe.workers.add(this);
      }

      override terminate(): void {
        scope.probe.workers.delete(this);
        super.terminate();
      }

      override postMessage(
        message: unknown,
        options?: StructuredSerializeOptions | Transferable[],
      ): void {
        if (
          message !== null &&
          typeof message === "object" &&
          "op" in message &&
          message.op === "close"
        )
          scope.probe.workers.delete(this);
        super.postMessage(message, options as StructuredSerializeOptions);
      }
    };
    globalThis.Worker = this.replacement;
  }

  async read(): Promise<readonly PagedMemory[]> {
    const current = await Promise.all(
      [...this.workers].map(
        (worker) =>
          new Promise<PagedMemory>((resolve, reject) => {
            const timer = setTimeout(() => {
              worker.removeEventListener("message", receive);
              reject(new Error("paged worker memory timed out"));
            }, 5_000);
            const receive = (event: MessageEvent): void => {
              if (event.data?.op !== "paged-memory") return;
              clearTimeout(timer);
              worker.removeEventListener("message", receive);
              resolve(event.data as PagedMemory);
            };
            worker.addEventListener("message", receive);
            worker.postMessage({ op: "paged-memory" });
          }),
      ),
    );
    this.samples.push(...current);
    return current;
  }

  get peakKiB(): number {
    return Math.max(0, ...this.samples.map((sample) => sample.committedKiB));
  }

  close(): void {
    if (this.state === "closed") return;
    this.state = "closed";
    if (globalThis.Worker === this.replacement) globalThis.Worker = this.NativeWorker;
    for (const worker of this.workers) worker.terminate();
    this.workers.clear();
  }

  [Symbol.dispose](): void {
    this.close();
  }
}
