type WorkerMessage<T, P> = { error: string; ok: false } | { ok: true; result: T } | { progress: P };

export function runWorker<T, P = never>(
  worker: Worker,
  message: unknown,
  timeoutMs: number,
  timeoutMessage: string,
  failureMessage: string,
  onProgress?: (progress: P) => void,
): Promise<T> {
  return new Promise<T>((resolve, reject) => {
    let latest: P | undefined;
    const detail = () => (latest === undefined ? "" : `; last progress: ${JSON.stringify(latest)}`);
    const timeout = setTimeout(() => reject(new Error(`${timeoutMessage}${detail()}`)), timeoutMs);
    worker.onmessage = (event: MessageEvent<WorkerMessage<T, P>>) => {
      if ("progress" in event.data) {
        latest = event.data.progress;
        onProgress?.(latest);
        return;
      }
      clearTimeout(timeout);
      if (event.data.ok) resolve(event.data.result);
      else reject(new Error(`${event.data.error}${detail()}`));
    };
    worker.onerror = (event) => {
      clearTimeout(timeout);
      reject(new Error(`${event.message || failureMessage}${detail()}`));
    };
    worker.postMessage(message);
  });
}
