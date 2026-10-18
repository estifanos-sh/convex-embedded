import { AbortController, AbortSignal } from "abortcontroller-polyfill/dist/abortcontroller";

import { Event } from "./events/event";
import { named } from "./events/name";
import { EventTarget } from "./events/target";
import type { Globals } from "./globals";

/** The global object's class: Convex's global object is an event target. */
class Window extends EventTarget {}

/**
 * `Event`, `EventTarget`, `AbortController` and `AbortSignal` (`udf-runtime/src/02_event.ts`,
 * `03_abort_signal.ts`): the global object becomes a `Window`, an event target; the abort classes
 * are `abortcontroller-polyfill` 1.7.6's, as Convex's are, so a signal is the polyfill's own
 * emitter and no `EventTarget`.
 */
export class Events {
  constructor(readonly globals: Globals) {}

  install(): void {
    const global = globalThis;
    named(Window, "Window");
    named(AbortController, "AbortController");
    named(AbortSignal, "AbortSignal");
    tag(Window, "Window");
    EventTarget.adopt(global);
    // QuickJS tags its global object `global`; Convex's is untagged, so it reads as its `Window`.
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
