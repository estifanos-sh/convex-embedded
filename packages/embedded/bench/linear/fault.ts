/**
 * A fault in the store thread's host loop, for the `ended` check alone: once armed, the next turn's
 * `exchange` throws as a host bug inside a turn does (a write into a detached buffer, `db7f4bd7`),
 * and every later one throws too. The addon's module is the one `require` caches, so its `Store` is
 * replaced in place, as `Crossings.wrap` replaces it; shipped code never reaches this file.
 */
export class Fault {
  private armed = false;
  /** The turns that threw. */
  thrown = 0;

  /** Arms the stores the addon `module` opens from now on. */
  static wrap(module: unknown): Fault {
    const exports = Object(module);
    const store: unknown = Reflect.get(exports, "Store");
    const open: unknown = Reflect.get(Object(store), "open");
    if (typeof open !== "function") throw new Error("the addon exports no Store.open");
    const remove: unknown = Reflect.get(Object(store), "delete");
    const fault = new Fault();
    Reflect.set(exports, "Store", {
      open: async (...args: unknown[]) => fault.held(await Reflect.apply(open, store, args)),
      ...(typeof remove === "function"
        ? { delete: (...args: unknown[]) => Reflect.apply(remove, store, args) }
        : {}),
    });
    return fault;
  }

  arm(): void {
    this.armed = true;
  }

  private held(addon: unknown): object {
    return new Proxy(Object(addon), {
      get: (target, property) => {
        const value: unknown = Reflect.get(target, property);
        if (typeof value !== "function") return value;
        if (property === "exchange")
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
