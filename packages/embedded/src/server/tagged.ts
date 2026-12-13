import { WIRE_SURFACE } from "../contract/generated";
import type { Logs } from "../../../../docs/spec/sync/hosted.yaml";

const WRITES = ["log", "info", "warn", "error", "debug", "trace"] as const;
const TIMERS = ["time", "timeLog", "timeEnd"] as const;

/** {@link Logs} */
export class Tagged {
  readonly #tag: string;

  constructor(id: string) {
    this.#tag = `${WIRE_SURFACE.recordTag}${id}`;
  }

  async run<T>(work: () => Promise<T>): Promise<T> {
    const tag = this.#tag;
    const plain = [...WRITES, ...TIMERS].map((method) => [method, console[method]] as const);
    for (const method of WRITES) console[method] = console[method].bind(console, tag);
    for (const method of TIMERS) {
      const timer: (label: string, ...args: unknown[]) => void = console[method];
      console[method] = (label?: string, ...args: unknown[]) =>
        timer.call(console, `'${tag}' ${label === undefined ? "default" : label}`, ...args);
    }
    try {
      return await work();
    } finally {
      for (const [method, write] of plain) console[method] = write;
    }
  }
}
