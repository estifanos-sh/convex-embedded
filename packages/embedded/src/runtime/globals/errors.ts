import type { Globals } from "./globals";
import { intrinsic } from "./intrinsic";

/** What V8's call sites answer that QuickJS's do not have, for a frame that is never eval'd or async. */
const SITES = {
  isEval: () => false,
  isAsync: () => false,
  isPromiseAll: () => false,
  getPromiseIndex: () => null,
  getEvalOrigin: () => undefined,
  getScriptNameOrSourceURL(this: NodeJS.CallSite): string | null {
    return this.getFileName() ?? null;
  },
};

/**
 * How errors carry their stacks (`udf-runtime/src/errors.ts`): `Error.prepareStackTrace` is
 * Convex's function, which prints a stack as Convex's `JsError` prints its frames
 * (`common/src/errors.rs`, `FrameData`'s `Display`), one `    at` line a frame and no header,
 * with the frames of the runtime's own code at either end left out. Convex prints source-mapped
 * locations; the device prints the bundle's. `Error.captureStackTrace` leaves an accessor, as
 * V8's does. QuickJS's own globals that V8 lacks are removed.
 */
export class Errors {
  constructor(readonly globals: Globals) {}

  install(): void {
    Reflect.deleteProperty(globalThis, "InternalError");
    const site = Errors.site();
    const shim = site?.getFileName() ?? null;
    const prototype: unknown = site === undefined ? undefined : Object.getPrototypeOf(site);
    if (typeof prototype === "object" && prototype !== null) {
      // V8's call sites carry no tag.
      Reflect.deleteProperty(prototype, Symbol.toStringTag);
      for (const [name, value] of Object.entries(SITES)) {
        Object.defineProperty(prototype, name, {
          value,
          writable: true,
          enumerable: false,
          configurable: true,
        });
      }
    }
    Error.prepareStackTrace = (_error: Error, frames: NodeJS.CallSite[]): string => {
      let first = 0;
      let last = frames.length;
      while (first < last && frames[first]?.getFileName() === shim) first += 1;
      while (last > first && frames[last - 1]?.getFileName() === shim) last -= 1;
      const lines: string[] = [];
      for (let at = first; at < last; at += 1) {
        const frame = frames[at];
        if (frame !== undefined) lines.push(Errors.line(frame));
      }
      return lines.join("\n");
    };
    const capture = intrinsic(Error, "captureStackTrace", "value");
    const replaced = {
      captureStackTrace: (target: object, constructorOpt?: unknown): void => {
        // Without a function to cut the stack at, it is cut at this one, so it shows no frame.
        Reflect.apply(capture, Error, [
          target,
          typeof constructorOpt === "function" ? constructorOpt : replaced,
        ]);
        let stack: unknown = Reflect.get(target, "stack");
        Object.defineProperty(target, "stack", {
          get: () => stack,
          set: (value: unknown) => {
            stack = value;
          },
          enumerable: false,
          configurable: true,
        });
      },
    }.captureStackTrace;
    Error.captureStackTrace = replaced;
  }

  /** A call site of the shim's own code, which names the shim's bundle. */
  private static site(): NodeJS.CallSite | undefined {
    let site: NodeJS.CallSite | undefined;
    const prepare: unknown = Reflect.get(Error, "prepareStackTrace");
    Error.prepareStackTrace = (_error: Error, frames: NodeJS.CallSite[]): string => {
      site = frames[0];
      return "";
    };
    // QuickJS prepares a stack when the error is made.
    Reflect.construct(Error, []);
    Reflect.set(Error, "prepareStackTrace", prepare);
    return site;
  }

  private static line(frame: NodeJS.CallSite): string {
    const name = frame.getFunctionName();
    const location = Errors.location(frame);
    if (frame.isConstructor()) return `    at new ${name ?? "<anonymous>"} (${location})`;
    return `    at ${name === null || name === "" ? "<anonymous>" : name} (${location})`;
  }

  private static location(frame: NodeJS.CallSite): string {
    if (frame.isNative()) return "native";
    const line = frame.getLineNumber();
    const column = frame.getColumnNumber();
    const position = line === null ? "" : column === null ? `:${line}` : `:${line}:${column}`;
    return `${frame.getFileName() ?? "<anonymous>"}${position}`;
  }
}
