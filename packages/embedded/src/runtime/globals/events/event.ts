import { named } from "./name";
import type { Dispatched } from "../../../../../../docs/spec/runtime/shim.yaml";

// docs/spec/runtime/shim.yaml, Dispatched
export const canceled = Symbol("[[canceledFlag]]");
export const stopped = Symbol("[[stopPropagationFlag]]");
export const halted = Symbol("[[stopImmediatePropagationFlag]]");
export const passive = Symbol("[[inPassiveListener]]");
export const dispatched = Symbol("[[dispatched]]");
const trusted = Symbol("[[isTrusted]]");
export const path = Symbol("[[path]]");
export const attributes = Symbol("[[attributes]]");

/** {@link Dispatched} */
export interface Attributes {
  [key: string]: unknown;
  type: unknown;
  bubbles: unknown;
  cancelable: unknown;
  composed: unknown;
  currentTarget: unknown;
  eventPhase: unknown;
  target: unknown;
  timeStamp: unknown;
}

/** {@link Dispatched} */
export interface Step {
  item: unknown;
  target: unknown;
  relatedTarget: unknown;
}

// docs/spec/runtime/shim.yaml, Dispatched
const isTrusted = function (this: unknown): unknown {
  return this instanceof Event ? this[trusted] : undefined;
};

/** {@link Dispatched} */
export class Event {
  [canceled] = false;
  [stopped]: unknown = false;
  [halted] = false;
  [passive] = false;
  [dispatched] = false;
  [trusted] = false;
  [path]: Step[] = [];
  [attributes]: Attributes;

  constructor(type?: unknown, eventInitDict?: Readonly<Record<string, unknown>>) {
    const init = { bubbles: false, cancelable: false, composed: false, ...eventInitDict };
    this[attributes] = {
      type: String(type),
      ...init,
      currentTarget: null,
      eventPhase: Event.NONE,
      target: null,
      timeStamp: Date.now(),
    };
    Reflect.defineProperty(this, "isTrusted", { enumerable: true, get: isTrusted });
  }

  get type(): unknown {
    return this[attributes].type;
  }

  get target(): unknown {
    return this[attributes].target;
  }

  get srcElement(): null {
    return null;
  }

  set srcElement(_: unknown) {}

  get currentTarget(): unknown {
    return this[attributes].currentTarget;
  }

  composedPath(): unknown[] {
    if (this[path].length === 0) return [];
    if (!this.currentTarget) throw new Error("assertion error");
    return [this.currentTarget];
  }

  static get NONE(): number {
    return 0;
  }

  static get CAPTURING_PHASE(): number {
    return 1;
  }

  static get AT_TARGET(): number {
    return 2;
  }

  static get BUBBLING_PHASE(): number {
    return 3;
  }

  get eventPhase(): unknown {
    return this[attributes].eventPhase;
  }

  stopPropagation(): void {
    this[stopped] = true;
  }

  get cancelBubble(): unknown {
    return this[stopped];
  }

  set cancelBubble(value: unknown) {
    this[stopped] = value;
  }

  stopImmediatePropagation(): void {
    this[stopped] = true;
    this[halted] = true;
  }

  get bubbles(): unknown {
    return this[attributes].bubbles;
  }

  get cancelable(): unknown {
    return this[attributes].cancelable;
  }

  get returnValue(): boolean {
    return !this[canceled];
  }

  set returnValue(value: unknown) {
    if (!value) this[canceled] = true;
  }

  preventDefault(): void {
    if (this[attributes].cancelable && !this[passive]) this[canceled] = true;
  }

  get defaultPrevented(): boolean {
    return this[canceled];
  }

  get composed(): unknown {
    return this[attributes].composed;
  }

  get initialized(): boolean {
    return true;
  }

  get timeStamp(): unknown {
    return this[attributes].timeStamp;
  }
}

Object.defineProperty(Event.prototype, Symbol.toStringTag, {
  value: "Event",
  enumerable: false,
  writable: false,
  configurable: true,
});

named(Event, "Event");
named(isTrusted, "get isTrusted");
