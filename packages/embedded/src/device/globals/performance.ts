import type { NativeClock } from "../engine";
import { EventTarget, required } from "./events/target";
import type { Globals } from "./globals";
import { Uncatchable } from "./uncatchable";

interface MarkOptions {
  startTime?: number;
  detail?: unknown;
}

interface MeasureOptions {
  start?: string | number;
  end?: string | number;
  duration?: number;
  detail?: unknown;
}

/** Convex's precision (`isolate/src/ops/time.rs` `secs_as_dom_high_res_ms`): down to 0.1 ms. */
const coarse = (ms: number): number => Math.floor(ms * 10) / 10;

const tag = (type: { prototype: object }, name: string): void => {
  Object.defineProperty(type.prototype, Symbol.toStringTag, {
    value: name,
    enumerable: false,
    writable: false,
    configurable: true,
  });
};

/**
 * `performance`, `Performance` and its entries (`udf-runtime/src/27_performance.ts`, from Deno's
 * User Timing): `now()` and `timeOrigin` from the engine's clock (`__native.clock`), which keeps
 * a query's `now()` at its start and advances a mutation's and an action's, marks and measures
 * kept on the one `performance`, each detail a structured clone. `Performance` is an
 * `EventTarget`; the constructors are illegal to call from outside.
 */
export class Performances {
  constructor(readonly globals: Globals) {}

  install(): void {
    const clock: NativeClock = this.globals.engine.natives.clock;
    const now = (): number => coarse(clock.now());
    const key = Symbol("illegalConstructorKey");
    const uncatchable = new Uncatchable(this.globals.engine.natives.run);

    class PerformanceEntry {
      #name: unknown;
      #entryType: string;
      #startTime: number;
      #duration: number;

      get name(): unknown {
        return this.#name;
      }

      get entryType(): string {
        return this.#entryType;
      }

      get startTime(): number {
        return this.#startTime;
      }

      get duration(): number {
        return this.#duration;
      }

      // A rest of parameters, so that `PerformanceEntry.length` is 0, as Convex's.
      constructor(
        ...args: [
          name?: unknown,
          entryType?: string,
          startTime?: number,
          duration?: number,
          illegal?: symbol,
        ]
      ) {
        const [name, entryType, startTime, duration, illegal] = args;
        if (illegal !== key) throw new TypeError("Illegal constructor");
        if (
          name === undefined ||
          entryType === undefined ||
          startTime === undefined ||
          duration === undefined
        ) {
          throw new Error("Internal error: missing mandatory parameters");
        }
        this.#name = name;
        this.#entryType = entryType;
        this.#startTime = startTime;
        this.#duration = duration;
      }

      toJSON(): Record<string, unknown> {
        return {
          name: this.#name,
          entryType: this.#entryType,
          startTime: this.#startTime,
          duration: this.#duration,
        };
      }
    }

    class PerformanceMark extends PerformanceEntry {
      #detail: unknown;

      get detail(): unknown {
        return this.#detail;
      }

      override get entryType(): string {
        return "mark";
      }

      constructor(name: unknown, options?: MarkOptions | null) {
        required(arguments.length, 1, "Failed to construct 'PerformanceMark'");
        if (
          options !== undefined &&
          options !== null &&
          typeof options !== "object" &&
          typeof options !== "function"
        ) {
          throw new TypeError(
            "Failed to construct 'PerformanceMark': The provided value is not of type 'PerformanceMarkOptions'.",
          );
        }
        const { detail = null, startTime = now() } = options ?? {};
        super(name, "mark", startTime, 0, key);
        if (startTime < 0) {
          throw new TypeError(
            `Cannot construct PerformanceMark: startTime cannot be negative, received ${startTime}`,
          );
        }
        this.#detail = structuredClone(detail);
      }

      override toJSON(): Record<string, unknown> {
        return {
          name: this.name,
          entryType: this.entryType,
          startTime: this.startTime,
          duration: this.duration,
          detail: this.detail,
        };
      }
    }

    class PerformanceMeasure extends PerformanceEntry {
      #detail: unknown;

      get detail(): unknown {
        return this.#detail;
      }

      override get entryType(): string {
        return "measure";
      }

      constructor(
        ...args: [
          name?: unknown,
          startTime?: number,
          duration?: number,
          detail?: unknown,
          illegal?: symbol,
        ]
      ) {
        const [name, startTime, duration, detail, illegal] = args;
        if (illegal !== key) throw new TypeError("Illegal constructor");
        if (name === undefined || startTime === undefined || duration === undefined) {
          throw new Error("Internal error: missing mandatory parameters");
        }
        super(name, "measure", startTime, duration, illegal);
        this.#detail = structuredClone(detail);
      }

      override toJSON(): Record<string, unknown> {
        return {
          name: this.name,
          entryType: this.entryType,
          startTime: this.startTime,
          duration: this.duration,
          detail: this.detail,
        };
      }
    }

    class Performance extends EventTarget {
      #entries: PerformanceEntry[] = [];
      #timeOrigin: number | undefined;
      onresourcetimingbufferfull: unknown = null;

      constructor(...args: [illegal?: symbol]) {
        if (args[0] !== key) throw new TypeError("Illegal constructor");
        super();
      }

      now(): number {
        return now();
      }

      get timeOrigin(): number {
        if (this.#timeOrigin === undefined) this.#timeOrigin = coarse(clock.origin());
        return this.#timeOrigin;
      }

      toJSON(): { timeOrigin: number } {
        return { timeOrigin: this.timeOrigin };
      }

      clearMarks(markName?: unknown): void {
        this.#entries = this.#entries.filter((entry) =>
          markName === undefined
            ? entry.entryType !== "mark"
            : !(entry.name === markName && entry.entryType === "mark"),
        );
      }

      clearMeasures(measureName?: unknown): void {
        this.#entries = this.#entries.filter((entry) =>
          measureName === undefined
            ? entry.entryType !== "measure"
            : !(entry.name === measureName && entry.entryType === "measure"),
        );
      }

      clearResourceTimings(): void {
        this.#entries = this.#entries.filter((entry) => entry.entryType !== "resource");
      }

      setResourceTimingBufferSize(_maxSize: unknown): void {
        required(
          arguments.length,
          1,
          "Failed to execute 'setResourceTimingBufferSize' on 'Performance'",
        );
      }

      getEntries(): PerformanceEntry[] {
        return this.#filter(undefined, undefined);
      }

      getEntriesByName(name: unknown, type?: unknown): PerformanceEntry[] {
        required(arguments.length, 1, "Failed to execute 'getEntriesByName' on 'Performance'");
        return this.#filter(name, type);
      }

      getEntriesByType(type: unknown): PerformanceEntry[] {
        required(arguments.length, 1, "Failed to execute 'getEntriesByType' on 'Performance'");
        return this.#filter(undefined, type);
      }

      mark(markName: unknown, markOptions?: MarkOptions | null): PerformanceMark {
        required(arguments.length, 1, "Failed to execute 'mark' on 'Performance'");
        const entry = new PerformanceMark(markName, markOptions);
        this.#entries.push(entry);
        return entry;
      }

      measure(
        measureName: unknown,
        startOrMeasureOptions?: string | MeasureOptions,
        endMark?: string,
      ): PerformanceMeasure {
        required(arguments.length, 1, "Failed to execute 'measure' on 'Performance'");
        const given = startOrMeasureOptions;
        if (given && typeof given === "object" && Object.keys(given).length > 0) {
          if (endMark) throw new TypeError('Options cannot be passed with "endMark"');
          if ("start" in given && "duration" in given && "end" in given) {
            throw new TypeError(
              'Cannot specify "start", "end", and "duration" together in options',
            );
          }
        }
        let endTime: number;
        if (endMark) {
          endTime = this.#timestamp(endMark);
        } else if (typeof given === "object" && given.end !== undefined) {
          endTime = this.#timestamp(given.end);
        } else if (
          typeof given === "object" &&
          given.start !== undefined &&
          given.duration !== undefined
        ) {
          endTime = this.#timestamp(given.start) + this.#timestamp(given.duration);
        } else {
          endTime = now();
        }
        let startTime: number;
        if (typeof given === "object" && given.start !== undefined) {
          startTime = this.#timestamp(given.start);
        } else if (
          typeof given === "object" &&
          given.end !== undefined &&
          given.duration !== undefined
        ) {
          startTime = this.#timestamp(given.end) - this.#timestamp(given.duration);
        } else if (typeof given === "string") {
          startTime = this.#timestamp(given);
        } else {
          startTime = 0;
        }
        const entry = new PerformanceMeasure(
          measureName,
          startTime,
          endTime - startTime,
          typeof given === "object" ? (given.detail ?? null) : null,
          key,
        );
        this.#entries.push(entry);
        return entry;
      }

      get eventCounts(): never {
        return uncatchable.unimplemented("get eventCounts", "Performance");
      }

      get timing(): never {
        return uncatchable.unimplemented("get timing", "Performance");
      }

      get navigation(): never {
        return uncatchable.unimplemented("get navigation", "Performance");
      }

      #timestamp(mark: string | number): number {
        if (typeof mark === "string") {
          const entry = this.#latest(mark, "mark");
          if (!entry) throw new DOMException(`Cannot find mark: "${mark}"`, "SyntaxError");
          return entry.startTime;
        }
        if (mark < 0) throw new TypeError(`Mark cannot be negative: received ${mark}`);
        return mark;
      }

      #latest(name: unknown, type: unknown): PerformanceEntry | undefined {
        for (let at = this.#entries.length - 1; at >= 0; at -= 1) {
          const entry = this.#entries[at];
          if (entry !== undefined && entry.name === name && entry.entryType === type) return entry;
        }
        return undefined;
      }

      #filter(name: unknown, type: unknown): PerformanceEntry[] {
        return this.#entries.filter(
          (entry) =>
            (name !== undefined ? entry.name === name : true) &&
            (type !== undefined ? entry.entryType === type : true),
        );
      }
    }

    tag(Performance, "Performance");
    tag(PerformanceEntry, "PerformanceEntry");
    tag(PerformanceMark, "PerformanceMark");
    tag(PerformanceMeasure, "PerformanceMeasure");
    for (const [name, value] of [
      ["Performance", Performance],
      ["PerformanceEntry", PerformanceEntry],
      ["PerformanceMark", PerformanceMark],
      ["PerformanceMeasure", PerformanceMeasure],
    ] as const) {
      Object.defineProperty(globalThis, name, { value, enumerable: false, configurable: true });
    }
    Object.defineProperty(globalThis, "performance", {
      value: new Performance(key),
      enumerable: true,
      configurable: true,
      writable: true,
    });
  }
}
