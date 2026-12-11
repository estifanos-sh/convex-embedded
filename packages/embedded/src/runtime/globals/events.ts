import { AbortController, AbortSignal } from "abortcontroller-polyfill/dist/abortcontroller";

import { Event } from "./events/event";
import { named } from "./events/name";
import { adopt, EventTarget } from "./events/target";
import type { Globals } from "./globals";
import type { Dispatched } from "../../../../../docs/spec/runtime/shim.yaml";

/** {@link Dispatched} */
class Window extends EventTarget {}

/** {@link Dispatched} */
export class Events {
  constructor(readonly globals: Globals) {}

  install(): void {
    const global = globalThis;
    named(Window, "Window");
    named(AbortController, "AbortController");
    named(AbortSignal, "AbortSignal");
    tag(Window, "Window");
    adopt(global);
    // docs/spec/runtime/shim.yaml, Defined
    Reflect.deleteProperty(global, Symbol.toStringTag);
    Object.setPrototypeOf(global, Window.prototype);
    Object.assign(global, { Event, EventTarget });
    tag(AbortController, "AbortController");
    tag(AbortSignal, "AbortSignal");
    Object.assign(global, { AbortController, AbortSignal });
  }
}

const tag = (constructor: { prototype: object }, name: string): void => {
  Object.defineProperty(constructor.prototype, Symbol.toStringTag, {
    value: name,
    enumerable: false,
    writable: false,
    configurable: true,
  });
};
