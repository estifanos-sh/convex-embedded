// docs/spec/runtime/shim.yaml, Dispatched
declare module "abortcontroller-polyfill/dist/abortcontroller" {
  export class AbortSignal {
    aborted: boolean;
    reason: unknown;
    onabort: ((event: unknown) => unknown) | null;
    addEventListener(type: string, callback: (event: unknown) => unknown, options?: unknown): void;
    removeEventListener(type: string, callback: (event: unknown) => unknown): void;
    dispatchEvent(event: unknown): boolean;
    throwIfAborted(): void;
    static timeout(time: number): AbortSignal;
    static any(signals: Iterable<AbortSignal>): AbortSignal;
  }
  export class AbortController {
    readonly signal: AbortSignal;
    abort(reason?: unknown): void;
  }
}
