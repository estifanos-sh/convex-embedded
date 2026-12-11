import { attributes, dispatched, Event, halted, passive, path } from "./event";
import { named } from "./name";
import type { Dispatched } from "../../../../../../docs/spec/runtime/shim.yaml";

/** {@link Dispatched} */
interface Options {
  [key: string]: unknown;
  capture: unknown;
}

interface Listener {
  callback: unknown;
  options: Options;
}

/** {@link Dispatched} */
interface Data {
  assignedSlot: boolean;
  hasActivationBehavior: boolean;
  host: null;
  listeners: Record<PropertyKey, Listener[]>;
  mode: string;
}

const data = Symbol();

const fresh = (): Data => ({
  assignedSlot: false,
  hasActivationBehavior: false,
  host: null,
  listeners: Object.create(null),
  mode: "",
});

/** {@link Dispatched} */
export const required = (length: number, needed: number, prefix: string): void => {
  if (length < needed) {
    throw new TypeError(
      `${prefix}: ${needed} argument${needed === 1 ? "" : "s"} required, but only ${length} present.`,
    );
  }
};

/** {@link Dispatched} */
const key = (value: unknown): PropertyKey =>
  typeof value === "symbol" || typeof value === "number" ? value : String(value);

const normalize = (options: unknown): Options =>
  typeof options !== "object" || options === null
    ? { capture: !!options }
    : { capture: false, passive: false, once: false, ...options };

const same = (listener: Listener, options: Options, callback: unknown): boolean =>
  listener.options.capture === options.capture && listener.callback === callback;

/** {@link Dispatched} */
const receiver = (self: EventTarget | undefined): EventTarget => {
  if (self !== undefined && self !== null) return self;
  const global: unknown = globalThis;
  if (global instanceof EventTarget) return global;
  throw new TypeError("The global object is no event target.");
};

/** {@link Dispatched} */
export class EventTarget {
  [data]: Data = fresh();

  addEventListener(type: unknown, callback: unknown, options?: unknown): void {
    const self = receiver(this);
    required(arguments.length, 2, "Failed to execute 'addEventListener' on 'EventTarget'");
    const normalized = normalize(options);
    if (callback === null) return;
    const { listeners } = self[data];
    const name = key(type);
    const list = Reflect.has(listeners, name) ? (listeners[name] ?? []) : (listeners[name] = []);
    if (list.some((listener) => same(listener, normalized, callback))) return;
    const signal: unknown = normalized.signal;
    if (signal) {
      const target = Object(signal);
      if (Reflect.get(target, "aborted")) return;
      const listen: unknown = Reflect.get(target, "addEventListener");
      if (typeof listen !== "function")
        throw new TypeError("signal.addEventListener is not a function");
      Reflect.apply(listen, signal, [
        "abort",
        () => self.removeEventListener(type, callback, normalized),
      ]);
    }
    list.push({ callback, options: normalized });
  }

  removeEventListener(type: unknown, callback: unknown, options?: unknown): void {
    const self = receiver(this);
    required(arguments.length, 2, "Failed to execute 'removeEventListener' on 'EventTarget'");
    const { listeners } = self[data];
    if (callback === null) return;
    const name = key(type);
    const held = listeners[name];
    // docs/spec/runtime/shim.yaml, Dispatched
    if (Reflect.has(listeners, name)) {
      listeners[name] = (held ?? []).filter((listener) => listener.callback !== callback);
    } else if (!held) {
      return;
    }
    const normalized = normalize(options);
    const list = listeners[name] ?? [];
    const at = list.findIndex((listener) => same(listener, normalized, callback));
    if (at >= 0) list.splice(at, 1);
  }

  dispatchEvent(event: Event): boolean {
    const self = receiver(this);
    required(arguments.length, 1, "Failed to execute 'dispatchEvent' on 'EventTarget'");
    const { listeners } = self[data];
    if (!Reflect.has(listeners, key(event.type))) {
      event[attributes].target = this;
      return true;
    }
    if (event[dispatched] || event.eventPhase !== Event.NONE) {
      throw new DOMException("Invalid event state.", "InvalidStateError");
    }
    return dispatch(self, event);
  }

  getParent(_event: unknown): null {
    return null;
  }
}

/** {@link Dispatched} */
export const adopt = (global: object): void => {
  Reflect.set(global, data, fresh());
};

Object.defineProperty(EventTarget.prototype, Symbol.toStringTag, {
  value: "EventTarget",
  enumerable: false,
  writable: false,
  configurable: true,
});

/** {@link Dispatched} */
const dispatch = (target: EventTarget, event: Event): boolean => {
  event[dispatched] = true;
  const related: unknown = Reflect.has(event, "relatedTarget")
    ? Reflect.get(event, "relatedTarget")
    : null;
  event[path].push({ item: target, target, relatedTarget: related });
  event[attributes].eventPhase = Event.CAPTURING_PHASE;
  event[attributes].eventPhase = Event.AT_TARGET;
  invoke(target, related, event);
  event[attributes].eventPhase = Event.NONE;
  event[attributes].currentTarget = null;
  event[path] = [];
  event[dispatched] = false;
  event.cancelBubble = false;
  event[halted] = false;
  return !event.defaultPrevented;
};

const invoke = (target: EventTarget, related: unknown, event: Event): void => {
  event[attributes].target = target;
  event[attributes].relatedTarget = related;
  if (event.cancelBubble) return;
  event[attributes].currentTarget = target;
  const { listeners } = target[data];
  const name = key(event.type);
  const held = listeners[name];
  if (!held) return;
  const handlers = held.length > 1 ? held.slice() : held;
  const count = handlers.length;
  for (let at = 0; at < count; at += 1) {
    const listener = handlers[at];
    if (listener === undefined || !(listeners[name] ?? []).includes(listener)) continue;
    const { capture, once } = listener.options;
    if (event.eventPhase === Event.BUBBLING_PHASE && capture) continue;
    if (once) {
      const current = listeners[name] ?? [];
      current.splice(current.indexOf(listener), 1);
    }
    if (listener.options.passive) event[passive] = true;
    const callback = listener.callback;
    if (typeof callback === "function") {
      Reflect.apply(callback, event.currentTarget, [event]);
    } else if (typeof callback === "object" && callback !== null) {
      const handle: unknown = Reflect.get(callback, "handleEvent");
      if (typeof handle === "function") Reflect.apply(handle, callback, [event]);
    } else {
      throw new TypeError(
        callback === undefined
          ? "Cannot read properties of undefined (reading 'call')"
          : "b.callback.call is not a function",
      );
    }
    event[passive] = false;
    if (event[halted]) return;
  }
};

named(EventTarget, "EventTarget");
