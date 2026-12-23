import type { JSONValue } from "convex/values";

import type { EnginePort, NativePort } from "./engine";
import type { Spelled } from "../../../../docs/spec/runtime/shim.yaml";

/** {@link Spelled} */
const STRINGIFY = JSON.stringify;

/** {@link Spelled} */
export class Ported implements EnginePort {
  constructor(readonly native: NativePort) {}

  readonly spelled = (argument: JSONValue): string => STRINGIFY(argument);
  readonly read = (op: number, argument: JSONValue) => this.native.read(op, this.spelled(argument));
  readonly write = (op: number, argument: JSONValue) =>
    this.native.write(op, this.spelled(argument));
  readonly sync = (op: number, argument: JSONValue) => this.native.sync(op, this.spelled(argument));
  readonly effect = (op: number, argument: JSONValue) =>
    this.native.effect(op, this.spelled(argument));
}
