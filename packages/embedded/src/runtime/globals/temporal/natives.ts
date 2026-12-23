import type { Spelled } from "../../../../../../docs/spec/runtime/shim.yaml";
import type { Laid } from "../../../../../../docs/spec/runtime/shim.yaml";

/** {@link Spelled} */
const STRINGIFY = JSON.stringify;

/** {@link Laid} {@link Spelled} */
export interface TemporalNatives {
  /** {@link Laid} */
  temporalMake(kind: string, record: string): object;
  /** {@link Laid} */
  temporalParse(kind: string, text: string, options: string | null): object | string | undefined;
  /** {@link Laid} */
  temporalGet(value: object, field: string): string | number | boolean | undefined;
  /** {@link Laid} */
  temporalCall(
    op: string,
    value: object,
    other: object | undefined,
    relativeTo: object | undefined,
    record: string,
  ): object | string | number | boolean | null;
  /** {@link Laid} */
  temporalIso(value: object): number[];
}

/** {@link Laid} */
export type TemporalRecord = Record<string, string | number | boolean>;

/** {@link Laid} {@link Spelled} */
export class Records {
  constructor(private readonly natives: TemporalNatives) {}

  temporalMake(kind: string, record: TemporalRecord): object {
    return this.natives.temporalMake(kind, STRINGIFY(record));
  }

  temporalParse(
    kind: string,
    text: string,
    options: TemporalRecord | null,
  ): object | string | undefined {
    return this.natives.temporalParse(kind, text, options === null ? null : STRINGIFY(options));
  }

  temporalGet(value: object, field: string): string | number | boolean | undefined {
    return this.natives.temporalGet(value, field);
  }

  temporalCall(
    op: string,
    value: object,
    other: object | undefined,
    relativeTo: object | undefined,
    record: TemporalRecord,
  ): object | string | number | boolean | null {
    return this.natives.temporalCall(op, value, other, relativeTo, STRINGIFY(record));
  }

  temporalIso(value: object): number[] {
    return this.natives.temporalIso(value);
  }
}
