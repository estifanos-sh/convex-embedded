import { Builtins } from "../intl/builtins";
import type { Core } from "./core";
import type { TemporalKind, TemporalSlots } from "./fields";
import type { Laid } from "../../../../../../docs/spec/runtime/shim.yaml";

/** {@link Laid} */
export interface Slot<T> {
  readonly self: T;
  readonly core: Core;
  readonly value: object;
}

/** {@link Laid} */
export class Brand<T> {
  constructor(
    readonly name: string,
    readonly kind: TemporalKind | undefined,
    readonly probe: (value: unknown) => Slot<T> | undefined,
  ) {}

  value(value: unknown): object | undefined {
    return this.probe(value)?.value;
  }

  /** {@link Laid} */
  slots(value: unknown): TemporalSlots | undefined {
    const slot = this.probe(value);
    return slot === undefined || this.kind === undefined
      ? undefined
      : slot.core.slots(this.kind, slot.value);
  }

  receive(value: unknown, method: string): T {
    const slot = this.probe(value);
    if (slot === undefined)
      throw Builtins.incompatible(`Temporal.${this.name}.prototype.${method}`, value);
    return slot.self;
  }

  read(self: unknown, check: string, name: string): unknown {
    this.receive(self, check);
    const slot = this.probe(self);
    return slot?.core.natives.temporalGet(slot.value, name);
  }
}
