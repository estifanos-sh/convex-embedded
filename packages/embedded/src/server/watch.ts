import { Value } from "../client/value";

export class Watch {
  static callback<B extends object, R>(callback: (q: B) => R, log: unknown[]): (q: B) => R;
  static callback<B extends object, R>(
    callback: ((q: B) => R) | undefined,
    log: unknown[],
  ): ((q: B) => R) | undefined;
  static callback<B extends object, R>(
    callback: ((q: B) => R) | undefined,
    log: unknown[],
  ): ((q: B) => R) | undefined {
    if (callback === undefined) return undefined;
    let first = true;
    return (q) => {
      const watched = first ? Watch.#builder(q, log) : q;
      first = false;
      return callback(watched);
    };
  }

  static step(kind: string, name: unknown, log: readonly unknown[]): Record<string, unknown> {
    return { [kind]: name, calls: log };
  }

  static #builder<B extends object>(builder: B, log: unknown[]): B {
    return new Proxy(builder, {
      get: (target, key) => {
        const member: unknown = Reflect.get(target, key, target);
        if (typeof member !== "function") return member;
        if (key === "export") return member.bind(target);
        return (...args: unknown[]) => {
          log.push([
            String(key),
            args.map((arg) => (arg === undefined ? { $undefined: null } : Value.clone(arg))),
          ]);
          const made: unknown = Reflect.apply(member, target, args);
          return typeof made === "object" && made !== null ? Watch.#builder(made, log) : made;
        };
      },
    });
  }
}
