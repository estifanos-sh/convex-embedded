import type { Counts } from "./pairs";

/**
 * Every store call an addon's stores answer, counted from outside the build that loaded it: its
 * module's `Store` is replaced by one whose stores count each call, the calls answered later by
 * ticket, and the bytes requests, tails and replies carry. The module is the one `require` caches
 * for the addon's path, so a build of another revision, loading the same path, is counted alike.
 * An addon built with the counting allocator (`--heap`) adds the bytes it allocated.
 */
export class Crossings {
  private calls = 0;
  private exchanges = 0;
  private waits = 0;
  private bytes = 0;

  private constructor(private readonly heap: (() => number) | undefined) {}

  /** Counts the stores the addon `module` opens from now on. */
  static wrap(module: unknown): Crossings {
    const exports = Object(module);
    const store: unknown = Reflect.get(exports, "Store");
    const open: unknown = Reflect.get(Object(store), "open");
    if (typeof open !== "function") throw new Error("the addon exports no Store.open");
    const read: unknown = Reflect.get(exports, "heapRead");
    const crossings = new Crossings(
      typeof read === "function"
        ? () => {
            const counts: unknown = Reflect.apply(read, exports, []);
            const allocated: unknown = Array.isArray(counts) ? counts[0] : undefined;
            return typeof allocated === "number" ? allocated : 0;
          }
        : undefined,
    );
    const remove: unknown = Reflect.get(Object(store), "delete");
    Reflect.set(exports, "Store", {
      open: async (...args: unknown[]) => crossings.counted(await Reflect.apply(open, store, args)),
      ...(typeof remove === "function"
        ? { delete: (...args: unknown[]) => Reflect.apply(remove, store, args) }
        : {}),
    });
    return crossings;
  }

  /** The addon's own store under a counted one, which an endpoint opens over. */
  static readonly raw: unique symbol = Symbol("raw");

  read(): Counts {
    return {
      calls: this.calls,
      exchanges: this.exchanges,
      waits: this.waits,
      bytes: this.bytes,
      ...(this.heap === undefined ? {} : { native: this.heap() }),
    };
  }

  /** `addon`, its calls and their replies counted. */
  private counted(addon: unknown): object {
    const target = Object(addon);
    return new Proxy(target, {
      get: (held, property) => {
        if (property === Crossings.raw) return held;
        const value: unknown = Reflect.get(held, property);
        if (typeof value !== "function") return value;
        if (property === "call" || property === "exchange")
          return (...args: unknown[]) => {
            if (property === "call") this.calls += 1;
            else this.exchanges += 1;
            for (const arg of args) {
              if (arg instanceof Uint8Array) this.bytes += arg.byteLength;
              else if (typeof arg === "number") this.bytes += 8;
            }
            const reply: unknown = Reflect.apply(value, held, args);
            if (typeof reply === "number") this.waits += 1;
            else if (reply instanceof Uint8Array) this.bytes += reply.length;
            return reply;
          };
        if (property === "settle")
          return (handler: (ticket: number, reply: Uint8Array) => void) =>
            Reflect.apply(value, held, [
              (ticket: number, reply: Uint8Array) => {
                this.bytes += reply.length;
                handler(ticket, reply);
              },
            ]);
        return (...args: unknown[]) => Reflect.apply(value, held, args);
      },
    });
  }
}
