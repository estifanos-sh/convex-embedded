import { Answers } from "../../src/client/answers";
import { EmbeddedInvariantError } from "../../src/lib/error";

/**
 * A fault in the store thread's host crossing, for the `ended` check alone: once armed, the next
 * batch given to the host throws as a host bug inside a turn does (a write into a detached buffer,
 * `db7f4bd7`), and every later one throws too. The addon's module is the one `require` caches, so
 * its `Host` is replaced in place, as `Crossings.wrap` replaces it; shipped code never reaches
 * this file.
 */
export class Fault {
  private armed = false;
  /** The batches that threw. */
  thrown = 0;

  /** Arms the stores the addon `module` opens from now on. */
  static wrap(module: unknown): Fault {
    const exports = Object(module);
    const host: unknown = Reflect.get(exports, "Host");
    const open: unknown = Reflect.get(Object(host), "open");
    if (typeof open !== "function") throw new Error("the addon exports no Host.open");
    const fault = new Fault();
    Reflect.set(exports, "Host", {
      open: async (...args: unknown[]) => fault.held(await Reflect.apply(open, host, args)),
      delete: (...args: unknown[]) =>
        Reflect.apply(Reflect.get(Object(host), "delete"), host, args),
    });
    return fault;
  }

  arm(): void {
    this.armed = true;
  }

  private held(hosted: unknown): object {
    return new Proxy(Object(hosted), {
      get: (target, property) => {
        const value: unknown = Reflect.get(target, property);
        if (typeof value !== "function") return value;
        if (property === "give")
          return (...args: unknown[]) => {
            if (this.armed) {
              this.thrown += 1;
              throw new TypeError("Cannot perform Construct on a detached ArrayBuffer");
            }
            return Reflect.apply(value, target, args);
          };
        return (...args: unknown[]) => Reflect.apply(value, target, args);
      },
    });
  }
}

/** Fails the landing of the next `count` publications' edits on the store thread, for the `watch` check. */
export class Unlanded {
  private left = 0;
  thrown = 0;

  constructor() {
    const edited: unknown = Reflect.get(Answers.prototype, "edited");
    if (typeof edited !== "function")
      throw new EmbeddedInvariantError("the bench found no publication landing to fail");
    const fails = (): boolean => {
      if (this.left === 0) return false;
      this.left -= 1;
      this.thrown += 1;
      return true;
    };
    Reflect.set(
      Answers.prototype,
      "edited",
      function (this: Answers, ...args: Parameters<Answers["edited"]>) {
        if (!fails()) return Reflect.apply(edited, this, args);
        throw new EmbeddedInvariantError("the bench failed a publication's landing");
      },
    );
  }

  arm(count: number): void {
    this.left = count;
  }
}
