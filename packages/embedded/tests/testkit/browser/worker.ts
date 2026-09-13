type WorkerMessage<T> = { error: string; ok: false } | { ok: true; result: T };

export function runWorker<T>(
  worker: Worker,
  message: unknown,
  timeoutMs: number,
  timeoutMessage: string,
  failureMessage: string,
): Promise<T> {
  return new Promise<T>((resolve, reject) => {
    const timeout = setTimeout(() => reject(new Error(timeoutMessage)), timeoutMs);
    worker.onmessage = (event: MessageEvent<WorkerMessage<T>>) => {
      clearTimeout(timeout);
      if (event.data.ok) resolve(event.data.result);
      else reject(new Error(event.data.error));
    };
    worker.onerror = (event) => {
      clearTimeout(timeout);
      reject(new Error(event.message || failureMessage));
    };
    worker.postMessage(message);
  });
}
