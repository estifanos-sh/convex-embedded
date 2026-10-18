import type { Options } from "./options";

/** ECMA-402's digit options, resolved (`SetNumberFormatDigitOptions`). */
export interface DigitSettings {
  minimumIntegerDigits: number;
  minimumFractionDigits: number;
  maximumFractionDigits: number;
  minimumSignificantDigits: number;
  maximumSignificantDigits: number;
  roundingIncrement: number;
  roundingMode: string;
  roundingPriority: string;
  trailingZeroDisplay: string;
  /** How the number rounds: `fraction`, `significant`, `more` or `less` precision. */
  rounding: "fraction" | "significant" | "more" | "less";
}

const INCREMENTS = [1, 2, 5, 10, 20, 25, 50, 100, 200, 250, 500, 1000, 2000, 2500, 5000];

/** Reads and resolves the digit options, in V8's order and with its texts (`intl-objects.cc`). */
export class Digits {
  static read(
    read: Options,
    mnfdDefault: number,
    mxfdDefault: number,
    compact: boolean,
  ): DigitSettings {
    const minimumIntegerDigits = read.number("minimumIntegerDigits", 1, 21, 1);
    const mnfd = read.get("minimumFractionDigits");
    const mxfd = read.get("maximumFractionDigits");
    const mnsd = read.get("minimumSignificantDigits");
    const mxsd = read.get("maximumSignificantDigits");
    const roundingIncrement = read.number("roundingIncrement", 1, 5000, 1);
    if (!INCREMENTS.includes(roundingIncrement))
      throw new RangeError("roundingIncrement value is out of range.");
    const roundingMode = read.string(
      "roundingMode",
      [
        "ceil",
        "floor",
        "expand",
        "trunc",
        "halfCeil",
        "halfFloor",
        "halfExpand",
        "halfTrunc",
        "halfEven",
      ],
      "halfExpand",
    );
    const roundingPriority = read.string(
      "roundingPriority",
      ["auto", "morePrecision", "lessPrecision"],
      "auto",
    );
    const trailingZeroDisplay = read.string(
      "trailingZeroDisplay",
      ["auto", "stripIfInteger"],
      "auto",
    );
    const hasSd = mnsd !== undefined || mxsd !== undefined;
    const hasFd = mnfd !== undefined || mxfd !== undefined;
    let needSd = true;
    let needFd = true;
    if (roundingPriority === "auto") {
      needSd = hasSd;
      if (needSd || (!hasFd && compact)) needFd = false;
    }
    const out: DigitSettings = {
      minimumIntegerDigits,
      minimumFractionDigits: 0,
      maximumFractionDigits: 0,
      minimumSignificantDigits: 0,
      maximumSignificantDigits: 0,
      roundingIncrement,
      roundingMode,
      roundingPriority,
      trailingZeroDisplay,
      rounding: "fraction",
    };
    if (needSd) {
      if (hasSd) {
        const min = Digits.option(mnsd, "minimumSignificantDigits", 1, 21, 1);
        out.minimumSignificantDigits = min;
        out.maximumSignificantDigits = Digits.option(mxsd, "maximumSignificantDigits", min, 21, 21);
      } else {
        out.minimumSignificantDigits = 1;
        out.maximumSignificantDigits = 21;
      }
    }
    if (needFd) {
      if (hasFd) {
        let min = Digits.option(mnfd, "minimumFractionDigits", 0, 100, -1);
        let max = Digits.option(mxfd, "maximumFractionDigits", 0, 100, -1);
        if (mnfd === undefined) {
          min = Math.min(mnfdDefault, max);
        } else if (mxfd === undefined) {
          max = Math.max(mxfdDefault, min);
        } else if (min > max) {
          throw new RangeError("maximumFractionDigits value is out of range.");
        }
        out.minimumFractionDigits = min;
        out.maximumFractionDigits = max;
      } else {
        out.minimumFractionDigits = mnfdDefault;
        out.maximumFractionDigits = mxfdDefault;
      }
    }
    if (!needSd && !needFd) {
      out.minimumFractionDigits = 0;
      out.maximumFractionDigits = 0;
      out.minimumSignificantDigits = 1;
      out.maximumSignificantDigits = 2;
      out.rounding = "more";
    } else if (roundingPriority === "morePrecision") {
      out.rounding = "more";
    } else if (roundingPriority === "lessPrecision") {
      out.rounding = "less";
    } else if (hasSd) {
      out.rounding = "significant";
    } else {
      out.rounding = "fraction";
    }
    if (roundingIncrement !== 1) {
      if (out.rounding !== "fraction") throw new TypeError("RoundingType is not fractionDigits");
      if (out.maximumFractionDigits !== out.minimumFractionDigits) {
        throw new RangeError("maximumFractionDigits value is out of range.");
      }
    }
    return out;
  }

  private static option(
    value: unknown,
    name: string,
    min: number,
    max: number,
    fallback: number,
  ): number {
    if (value === undefined) return fallback;
    const number = Number(value);
    if (Number.isNaN(number) || number < min || number > max)
      throw new RangeError(`${name} value is out of range.`);
    return Math.floor(number);
  }

  /** The settings as the natives' options string. */
  static spec(digits: DigitSettings): string {
    return [
      `minimumIntegerDigits=${digits.minimumIntegerDigits}`,
      `minimumFractionDigits=${digits.minimumFractionDigits}`,
      `maximumFractionDigits=${digits.maximumFractionDigits}`,
      `minimumSignificantDigits=${digits.minimumSignificantDigits}`,
      `maximumSignificantDigits=${digits.maximumSignificantDigits}`,
      `roundingIncrement=${digits.roundingIncrement}`,
      `roundingMode=${digits.roundingMode}`,
      `trailingZeroDisplay=${digits.trailingZeroDisplay}`,
      `rounding=${digits.rounding}`,
    ].join(";");
  }

  /** The digit fields `resolvedOptions` reports, in V8's order. */
  static resolved(
    digits: DigitSettings,
    out: Record<string, unknown>,
    fractionWithSignificant: boolean,
  ): void {
    out.minimumIntegerDigits = digits.minimumIntegerDigits;
    const significant = digits.rounding !== "fraction";
    const fraction = digits.rounding !== "significant";
    if (fraction && (fractionWithSignificant || !significant)) {
      out.minimumFractionDigits = digits.minimumFractionDigits;
      out.maximumFractionDigits = digits.maximumFractionDigits;
    }
    if (significant) {
      out.minimumSignificantDigits = digits.minimumSignificantDigits;
      out.maximumSignificantDigits = digits.maximumSignificantDigits;
    }
  }
}
