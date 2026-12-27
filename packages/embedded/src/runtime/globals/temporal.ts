import type { Globals } from "./globals";
import { Builtins } from "./intl/builtins";
import { Icu } from "./intl/icu";
import { Locale } from "./intl/locale";
import { Core } from "./temporal/core";
import { Kind, type KindName } from "./temporal/kind";
import { Records } from "./temporal/natives";
import type { Laid } from "../../../../../docs/spec/runtime/shim.yaml";
import type { Temporal } from "../../../../../docs/spec/runtime/globals.yaml";

/** {@link Laid} {@link Temporal} */
export class Temporals {
  readonly core: Core;
  readonly kinds: Record<KindName, Kind>;

  constructor(readonly globals: Globals) {
    const natives = globals.engine.natives.intl;
    this.core = new Core(new Records(natives), new Icu(natives, (value) => Locale.tag(value)));
    this.kinds = {
      PlainDate: new Kind(this, "PlainDate"),
      PlainTime: new Kind(this, "PlainTime"),
      PlainDateTime: new Kind(this, "PlainDateTime"),
      ZonedDateTime: new Kind(this, "ZonedDateTime"),
      Duration: new Kind(this, "Duration"),
      Instant: new Kind(this, "Instant"),
      PlainYearMonth: new Kind(this, "PlainYearMonth"),
      PlainMonthDay: new Kind(this, "PlainMonthDay"),
    };
  }

  install(): void {
    const temporal = {};
    Builtins.tag(temporal, "Temporal");
    Builtins.method(temporal, "Now", {});
    for (const kind of Object.values(this.kinds)) kind.install(temporal);
    Builtins.method(globalThis, "Temporal", temporal);
    this.now(temporal);
    this.date();
  }

  /** {@link Laid} {@link Temporal} */
  private now(temporal: object): void {
    const core = this.core;
    const kind = this.kinds.Instant;
    const clock = Date.now;
    const instant = (): object => kind.wrap(core.milliseconds(Reflect.apply(clock, Date, [])));
    const zoned = (timeZone: unknown = "UTC"): unknown =>
      Temporals.invoke(instant(), "toZonedDateTimeISO", [timeZone]);
    const part =
      (name: string) =>
      (timeZone: unknown = "UTC"): unknown =>
        Temporals.invoke(zoned(timeZone), name, []);
    const functions: Array<[string, (...args: never[]) => unknown]> = [
      ["instant", instant],
      ["timeZoneId", (): string => "UTC"],
      ["plainDateTimeISO", part("toPlainDateTime")],
      ["zonedDateTimeISO", zoned],
      ["plainDateISO", part("toPlainDate")],
      ["plainTimeISO", part("toPlainTime")],
    ];
    const now = {};
    for (const [name, body] of functions) {
      Object.defineProperty(now, name, {
        value: Builtins.named(body, name, 0),
        writable: true,
        configurable: true,
      });
    }
    Builtins.tag(now, "Temporal.Now");
    Reflect.set(temporal, "Now", now);
  }

  /** {@link Laid} {@link Temporal} */
  private static invoke(value: unknown, name: string, args: unknown[]): unknown {
    const target = Core.receiver(value) ?? {};
    const method: unknown = Reflect.get(target, name);
    if (typeof method !== "function") throw new TypeError(`${name} is not a function`);
    return Reflect.apply(method, target, args);
  }

  /** {@link Laid} */
  private date(): void {
    const core = this.core;
    const kind = this.kinds.Instant;
    const getTime: unknown = Reflect.get(Date.prototype, "getTime");
    const toTemporalInstant = function (this: unknown): object {
      let time: number;
      try {
        if (typeof getTime !== "function") throw new TypeError("getTime");
        time = Number(Reflect.apply(getTime, this, []));
      } catch {
        throw Builtins.incompatible("Date.prototype.toTemporalInstant", this);
      }
      if (!Number.isFinite(time)) {
        throw new RangeError(
          `The number ${time} cannot be converted to a BigInt because it is not an integer`,
        );
      }
      return kind.wrap(core.nanoseconds(BigInt(time) * 1_000_000n));
    };
    Builtins.method(
      Date.prototype,
      "toTemporalInstant",
      Builtins.named(toTemporalInstant, "toTemporalInstant", 0),
    );
  }
}
