// `Event`, `EventTarget`, `AbortController`, `AbortSignal` and `DOMException` as Convex's runtime
// defines them: construction, dispatch, listener options, the global object as a target, abort.
import { each, query } from "./lib.ts";

const names = (object: object): string[] => Object.getOwnPropertyNames(object);
const symbols = (object: object): string[] =>
  Object.getOwnPropertySymbols(object).map((symbol) => String(symbol.description));

export const eventShape = query(() =>
  each([
    () => {
      const event = new Event("ping");
      return [
        event.type,
        event.bubbles,
        event.cancelable,
        event.composed,
        event.eventPhase,
        event.target,
        event.currentTarget,
        event.defaultPrevented,
        event.returnValue,
        event.isTrusted,
        event.cancelBubble,
        event.srcElement,
        typeof event.timeStamp,
        event.composedPath(),
        Object.keys(event),
        symbols(event),
        JSON.stringify(event),
        String(event),
        Object.prototype.toString.call(event),
      ];
    },
    () => {
      const event = new Event("x", {
        bubbles: 1,
        cancelable: "yes",
        extra: 3,
      } as unknown as EventInit);
      return [event.bubbles, event.cancelable, event.composed];
    },
    // eslint-disable-next-line @typescript-eslint/no-explicit-any
    () => new (Event as any)().type,
    () => new Event(null as unknown as string).type,
    () => new Event("a", { type: "b" } as EventInit).type,
    () => [Event.NONE, Event.CAPTURING_PHASE, Event.AT_TARGET, Event.BUBBLING_PHASE],
    () => [Event.prototype.hasOwnProperty("NONE"), names(Event.prototype)],
    () => {
      const descriptor = Object.getOwnPropertyDescriptor(new Event("x"), "isTrusted");
      return [
        descriptor?.enumerable,
        descriptor?.configurable,
        typeof descriptor?.get,
        descriptor?.get?.name,
      ];
    },
    () => {
      const event = new Event("x", { cancelable: true });
      event.preventDefault();
      const plain = new Event("x");
      plain.preventDefault();
      return [event.defaultPrevented, event.returnValue, plain.defaultPrevented];
    },
    () => {
      const event = new Event("x");
      event.returnValue = false;
      event.cancelBubble = true;
      return [event.defaultPrevented, event.cancelBubble];
    },
    () => {
      const event = new Event("x");
      event.stopImmediatePropagation();
      return event.cancelBubble;
    },
  ]),
);

export const targetDispatch = query(() =>
  each([
    () => {
      const target = new EventTarget();
      const log: unknown[] = [];
      target.addEventListener("ping", function (this: unknown, event) {
        log.push([
          "first",
          this === target,
          event.target === target,
          event.currentTarget === target,
        ]);
        log.push([event.eventPhase, event.composedPath().length]);
      });
      target.addEventListener("ping", {
        handleEvent: (event: Event) => log.push(["object", event.type]),
      });
      const event = new Event("ping");
      const result = target.dispatchEvent(event);
      log.push([result, event.eventPhase, event.currentTarget, event.target === target]);
      return log;
    },
    () => {
      const target = new EventTarget();
      const event = new Event("none");
      const result = target.dispatchEvent(event);
      return [result, event.target === target];
    },
    () => {
      const target = new EventTarget();
      const log: string[] = [];
      const listener = () => log.push("once");
      target.addEventListener("x", listener, { once: true });
      target.addEventListener("x", listener, { once: true });
      target.dispatchEvent(new Event("x"));
      target.dispatchEvent(new Event("x"));
      return log;
    },
    () => {
      const target = new EventTarget();
      const log: string[] = [];
      const listener = () => log.push("hit");
      target.addEventListener("x", listener, true);
      target.addEventListener("x", listener, false);
      target.addEventListener("x", listener, { capture: true });
      target.dispatchEvent(new Event("x"));
      target.removeEventListener("x", listener, true);
      target.dispatchEvent(new Event("x"));
      return log;
    },
    () => {
      const target = new EventTarget();
      const log: string[] = [];
      target.addEventListener("x", (event) => {
        log.push("a");
        event.stopImmediatePropagation();
      });
      target.addEventListener("x", () => log.push("b"));
      target.dispatchEvent(new Event("x"));
      return log;
    },
    () => {
      const target = new EventTarget();
      let prevented: unknown[] = [];
      target.addEventListener(
        "x",
        (event) => {
          event.preventDefault();
          prevented.push(event.defaultPrevented);
        },
        { passive: true },
      );
      const event = new Event("x", { cancelable: true });
      prevented.push(target.dispatchEvent(event));
      return prevented;
    },
    () => {
      const target = new EventTarget();
      const result: unknown[] = [];
      target.addEventListener("x", (event) => {
        result.push(target.dispatchEvent.bind(target, event));
        try {
          target.dispatchEvent(event);
        } catch (error) {
          result.push(String(error), (error as DOMException).name, (error as DOMException).code);
        }
      });
      target.dispatchEvent(new Event("x"));
      return result.length;
    },
    () => {
      const target = new EventTarget();
      target.addEventListener("x", () => {
        throw new Error("listener threw");
      });
      const event = new Event("x");
      try {
        target.dispatchEvent(event);
      } catch (error) {
        return [String(error), event.eventPhase];
      }
      return "no throw";
    },
    () => {
      const target = new EventTarget();
      const log: string[] = [];
      const second = () => log.push("second");
      target.addEventListener("x", () => {
        log.push("first");
        target.removeEventListener("x", second);
      });
      target.addEventListener("x", second);
      target.dispatchEvent(new Event("x"));
      return log;
    },
    () => {
      const target = new EventTarget();
      const controller = new AbortController();
      const log: string[] = [];
      target.addEventListener("x", () => log.push("hit"), { signal: controller.signal });
      target.dispatchEvent(new Event("x"));
      controller.abort();
      target.dispatchEvent(new Event("x"));
      target.addEventListener("x", () => log.push("late"), { signal: controller.signal });
      target.dispatchEvent(new Event("x"));
      return log;
    },
    () => new EventTarget().addEventListener("x", null),
  ]),
);

export const targetErrors = query(() =>
  each([
    // eslint-disable-next-line @typescript-eslint/no-explicit-any
    () => (new EventTarget() as any).addEventListener("x"),
    // eslint-disable-next-line @typescript-eslint/no-explicit-any
    () => (new EventTarget() as any).removeEventListener(),
    // eslint-disable-next-line @typescript-eslint/no-explicit-any
    () => (new EventTarget() as any).dispatchEvent(),
    () => {
      const target = new EventTarget();
      target.addEventListener("x", 5 as unknown as EventListener);
      return target.dispatchEvent(new Event("x"));
    },
    () => {
      const target = new EventTarget();
      target.addEventListener("x", undefined as unknown as EventListener);
      return target.dispatchEvent(new Event("x"));
    },
    () => {
      const target = new EventTarget();
      target.addEventListener("x", () => {});
      return target.dispatchEvent({ type: "x" } as Event);
    },
    () => [names(EventTarget.prototype), String(new EventTarget()), Object.keys(new EventTarget())],
  ]),
);

export const globalTarget = query(() =>
  each([
    () => [
      Object.prototype.toString.call(globalThis),
      globalThis instanceof EventTarget,
      Object.getPrototypeOf(Object.getPrototypeOf(globalThis)) === EventTarget.prototype,
      typeof (globalThis as { Window?: unknown }).Window,
      globalThis.constructor.name,
    ],
    () => {
      const log: string[] = [];
      addEventListener("custom", (event) => log.push(event.type));
      dispatchEvent(new Event("custom"));
      return log;
    },
    () =>
      ["Event", "EventTarget", "AbortController", "AbortSignal", "DOMException"].map((name) => {
        const descriptor = Object.getOwnPropertyDescriptor(globalThis, name);
        return [name, descriptor?.writable, descriptor?.enumerable, descriptor?.configurable];
      }),
  ]),
);

export const abort = query(() =>
  each([
    () => {
      const controller = new AbortController();
      const { signal } = controller;
      const log: unknown[] = [
        signal.aborted,
        signal.reason,
        Object.keys(controller),
        Object.keys(signal),
      ];
      signal.addEventListener("abort", (event) =>
        log.push(["listener", event.type, event instanceof Event]),
      );
      signal.onabort = () => log.push("onabort");
      controller.abort();
      controller.abort();
      const reason = signal.reason as Error;
      log.push(signal.aborted, reason.name, reason.message, reason instanceof DOMException);
      return log;
    },
    () => {
      const controller = new AbortController();
      controller.abort("why");
      return [controller.signal.reason, controller.signal.aborted];
    },
    () => {
      const controller = new AbortController();
      controller.abort(new Error("stop"));
      controller.signal.throwIfAborted();
    },
    () => {
      const controller = new AbortController();
      controller.signal.throwIfAborted();
      return "not aborted";
    },
    () => [
      String(new AbortController()),
      String(new AbortController().signal),
      Object.prototype.toString.call(new AbortController()),
      Object.prototype.toString.call(new AbortController().signal),
      new AbortController().signal instanceof EventTarget,
    ],
    () => {
      const first = new AbortController();
      const second = new AbortController();
      second.abort("second");
      return AbortSignal.any([first.signal, second.signal]).reason;
    },
    () => {
      const first = new AbortController();
      const any = AbortSignal.any([first.signal]);
      first.abort("later");
      return [any.aborted, any.reason];
    },
    () => new AbortSignal().aborted,
    () => names(AbortSignal.prototype),
  ]),
);

export const domException = query(() =>
  each([
    () => {
      const error = new DOMException("gone", "NotFoundError");
      return [
        error.name,
        error.message,
        error.code,
        String(error),
        Object.prototype.toString.call(error),
        error instanceof Error,
        error instanceof DOMException,
        Object.keys(error),
        JSON.stringify(error),
        Object.getOwnPropertyNames(error).includes("stack"),
      ];
    },
    () => {
      const error = new DOMException();
      return [error.name, error.message, error.code];
    },
    () => [
      new DOMException(undefined, undefined).name,
      new DOMException(null as unknown as string, null as unknown as string).name,
    ],
    () => [new DOMException("x", "Custom").code, new DOMException("x", "DataCloneError").code],
    () => [
      DOMException.ABORT_ERR,
      DOMException.prototype.TIMEOUT_ERR,
      DOMException.length,
      DOMException.name,
    ],
    () => {
      const descriptor = Object.getOwnPropertyDescriptor(DOMException, "NOT_FOUND_ERR");
      return [descriptor?.writable, descriptor?.enumerable, descriptor?.configurable];
    },
    () => {
      const descriptor = Object.getOwnPropertyDescriptor(DOMException.prototype, "name");
      return [descriptor?.enumerable, descriptor?.configurable, typeof descriptor?.get];
    },
    () => Object.getPrototypeOf(DOMException.prototype) === Error.prototype,
  ]),
);
