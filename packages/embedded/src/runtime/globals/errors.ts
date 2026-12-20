import type { Globals } from "./globals";
import { intrinsic } from "./intrinsic";
import type { Stacks } from "../../../../../docs/spec/runtime/shim.yaml";

/** {@link Stacks} */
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

/** {@link Stacks} */
export class Errors {
  constructor(readonly globals: Globals) {}

  install(): void {
    Reflect.deleteProperty(globalThis, "InternalError");
    Reflect.deleteProperty(globalThis, "Atomics");
    const site = Errors.site();
    const shim = site?.getFileName() ?? null;
    const prototype: unknown = site === undefined ? undefined : Object.getPrototypeOf(site);
    if (typeof prototype === "object" && prototype !== null) {
      // docs/spec/runtime/shim.yaml, Stacks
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
        // docs/spec/runtime/shim.yaml, Stacks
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

  /** {@link Stacks} */
  private static site(): NodeJS.CallSite | undefined {
    let site: NodeJS.CallSite | undefined;
    const prepare: unknown = Reflect.get(Error, "prepareStackTrace");
    Error.prepareStackTrace = (_error: Error, frames: NodeJS.CallSite[]): string => {
      site = frames[0];
      return "";
    };
    // docs/spec/runtime/shim.yaml, Stacks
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
