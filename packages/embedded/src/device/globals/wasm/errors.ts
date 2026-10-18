/**
 * `WebAssembly.CompileError`, `LinkError`, `RuntimeError` and `SuspendError`: native errors, as
 * V8 defines them, each with `name` and an empty `message` on its prototype.
 */
export class CompileError extends Error {
  constructor(message?: string, ...options: [ErrorOptions?]) {
    super(message, ...options);
  }
}

export class LinkError extends Error {
  constructor(message?: string, ...options: [ErrorOptions?]) {
    super(message, ...options);
  }
}

export class RuntimeError extends Error {
  constructor(message?: string, ...options: [ErrorOptions?]) {
    super(message, ...options);
  }
}

export class SuspendError extends Error {
  constructor(message?: string, ...options: [ErrorOptions?]) {
    super(message, ...options);
  }
}

/** Gives each error class's prototype its `name` and `message`, as V8's native errors have. */
export class Errors {
  install(): void {
    for (const [error, name] of [
      [CompileError, "CompileError"],
      [LinkError, "LinkError"],
      [RuntimeError, "RuntimeError"],
      [SuspendError, "SuspendError"],
    ] as const) {
      for (const [key, value] of [
        ["name", name],
        ["message", ""],
      ]) {
        Object.defineProperty(error.prototype, key, {
          value,
          writable: true,
          enumerable: false,
          configurable: true,
        });
      }
    }
  }
}
