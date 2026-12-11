import type { Laid } from "../../../../../../docs/spec/runtime/shim.yaml";
/** {@link Laid} */
export interface TemporalNatives {
  /** {@link Laid} */
  temporalMake(kind: string, record: TemporalRecord): object;
  /** {@link Laid} */
  temporalParse(
    kind: string,
    text: string,
    options: TemporalRecord | null,
  ): object | string | undefined;
  /** {@link Laid} */
  temporalGet(value: object, field: string): string | number | boolean | undefined;
  /** {@link Laid} */
  temporalCall(
    op: string,
    value: object,
    other: object | undefined,
    relativeTo: object | undefined,
    record: TemporalRecord,
  ): object | string | number | boolean | null;
  /** {@link Laid} */
  temporalIso(value: object): number[];
}

/** {@link Laid} */
export type TemporalRecord = Record<string, string | number | boolean>;
