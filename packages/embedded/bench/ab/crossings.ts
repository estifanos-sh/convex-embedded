/** What a side's operations have cost beside time, as running totals. */
interface Counts {
  /** Store calls: each an encoded request and its reply. */
  readonly calls: number;
  /** The core turns: each a batch of inputs exchanged for the effects it released. */
  readonly exchanges: number;
  /** The calls answered later, by ticket: a store job on the store's thread, two thread wakes. */
  readonly waits: number;
  /** The bytes the calls carried: requests, their tails and replies. */
  readonly bytes: number;
  /** The bytes the store's artifact allocated, where its build counts them (`--heap`). */
  readonly native?: number;
}

/**
 * Every crossing into the addon's host, counted from outside the build that loaded it: its
 * module's `Host` is replaced by one whose stores count each call (each answered later, on the
 * host's thread), each input batch given, and the bytes requests, tails, replies and the effects
 * the host hands back carry. The module is the one `require` caches for the addon's path, so a
 * build of another revision, loading the same path, is counted alike. An addon built with the
 * counting allocator (`--heap`) adds the bytes it allocated.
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
    const host: unknown = Reflect.get(exports, "Host");
    const open: unknown = Reflect.get(Object(host), "open");
    if (typeof open !== "function") throw new Error("the addon exports no Host.open");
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
    Reflect.set(exports, "Host", {
      open: async (...args: unknown[]) => {
        const effects: unknown = args.at(-1);
        const counted =
          typeof effects === "function"
            ? [
                ...args.slice(0, -1),
                (reply: Uint8Array) => {
                  crossings.bytes += reply.length;
                  Reflect.apply(effects, undefined, [reply]);
                },
              ]
            : args;
        return crossings.counted(await Reflect.apply(open, host, counted));
      },
      delete: (...args: unknown[]) =>
        Reflect.apply(Reflect.get(Object(host), "delete"), host, args),
    });
    return crossings;
  }

  read(): Counts {
    return {
      calls: this.calls,
      exchanges: this.exchanges,
      waits: this.waits,
      bytes: this.bytes,
      ...(this.heap === undefined ? {} : { native: this.heap() }),
    };
  }

  /** `hosted`, its calls, input batches and their replies counted. */
  private counted(hosted: unknown): object {
    return new Proxy(Object(hosted), {
      get: (held, property) => {
        const value: unknown = Reflect.get(held, property);
        if (typeof value !== "function") return value;
        if (property !== "call" && property !== "give")
          return (...args: unknown[]) => Reflect.apply(value, held, args);
        return (...args: unknown[]) => {
          for (const arg of args) if (arg instanceof Uint8Array) this.bytes += arg.byteLength;
          if (property === "give") {
            this.exchanges += 1;
            return Reflect.apply(value, held, args);
          }
          this.calls += 1;
          this.waits += 1;
          const reply: unknown = Reflect.apply(value, held, args);
          return Promise.resolve(reply).then((answer) => {
            if (answer instanceof Uint8Array) this.bytes += answer.length;
            return answer;
          });
        };
      },
    });
  }
}
