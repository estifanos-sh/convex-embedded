import type { GenericDocument } from "convex/server";

import { Filter } from "../client/filter";
import { Value } from "../client/value";
import { canonicalJson } from "../lib/hash";
import type { Again } from "../../../../docs/spec/fields/disclosure.yaml";
import type { Capture, HostedReader } from "./capture";
import { Watch } from "./watch";

/** {@link Again} */
export class Shared {
  static system(capture: Capture, real: HostedReader["system"]): HostedReader["system"] {
    return new Proxy(real, {
      get: (target, key) => {
        const member: unknown = Reflect.get(target, key, target);
        if (typeof member !== "function") return member;
        if (key === "get")
          return (...args: unknown[]) =>
            capture.call(canonicalJson({ system: "get", args }), () =>
              Reflect.apply(member, target, args),
            );
        if (key === "query")
          return (table: string) =>
            Shared.#query(capture, Reflect.apply(member, target, [table]), table, []);
        return member.bind(target);
      },
    });
  }

  static storage<S extends object>(capture: Capture, real: S): S {
    return new Proxy(real, {
      get: (target, key) => {
        const member: unknown = Reflect.get(target, key, target);
        if (typeof member !== "function") return member;
        return (...args: unknown[]) =>
          capture.call(canonicalJson({ storage: String(key), args }), () =>
            Reflect.apply(member, target, args),
          );
      },
    });
  }

  static #query<Q extends object>(
    capture: Capture,
    real: Q,
    table: string,
    steps: readonly unknown[],
  ): Q {
    const asked = (read: Record<string, unknown>) => canonicalJson({ system: table, steps, read });
    return new Proxy(real, {
      get: (target, key) => {
        const member: unknown = Reflect.get(target, key, target);
        if (typeof member !== "function") return member;
        const run = <T>(...args: unknown[]): T => Reflect.apply(member, target, args);
        const rows = async (
          read: Record<string, unknown>,
          fetch: () => Promise<GenericDocument[]>,
        ) => (await capture.documents(asked(read), fetch)).map((row) => Value.clone(row));
        const one = async (read: Record<string, unknown>) =>
          (
            await rows(read, async () => {
              const row = await run<Promise<GenericDocument | null>>();
              return row === null ? [] : [row];
            })
          )[0] ?? null;
        const chained = (made: unknown, step: unknown) =>
          typeof made === "object" && made !== null
            ? Shared.#query(capture, made, table, [...steps, step])
            : made;
        switch (key) {
          case "collect":
            return () => rows({ collect: true }, () => run<Promise<GenericDocument[]>>());
          case "take":
            return (n: number) => rows({ take: n }, () => run<Promise<GenericDocument[]>>(n));
          case "first":
            return () => one({ first: true });
          case "unique":
            return () => one({ unique: true });
          case "paginate":
            return (options: unknown) =>
              capture.call(asked({ paginate: options }), () => run<Promise<unknown>>(options));
          case Symbol.asyncIterator:
            return () =>
              Shared.#walk(capture, asked({ walk: true }), () =>
                run<AsyncIterator<GenericDocument>>(),
              );
          case "fullTableScan":
            return () => chained(run(), { scan: true });
          case "order":
            return (order: unknown) => chained(run(order), { order });
          case "filter":
            return (predicate: Parameters<typeof Filter.serialize>[0]) =>
              chained(run(predicate), { filter: Filter.serialize(predicate) });
          case "withIndex":
          case "withSearchIndex":
            return (name: unknown, build?: (q: object) => unknown) => {
              const log: unknown[] = [];
              const made = run(name, Watch.callback(build, log));
              return chained(made, Watch.step(String(key), name, log));
            };
          default:
            return member.bind(target);
        }
      },
    });
  }

  static async *#walk(
    capture: Capture,
    key: string,
    open: () => AsyncIterator<GenericDocument>,
  ): AsyncGenerator<GenericDocument> {
    for await (const row of capture.stream(key, open)) yield Value.clone(row);
  }
}
