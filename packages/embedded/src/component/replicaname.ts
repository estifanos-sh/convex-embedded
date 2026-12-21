import type { Owner } from "../../../../docs/spec/fields/ids.yaml";
import type { Sent } from "../../../../docs/spec/sync/push.yaml";
import { replicaRefused } from "../lib/error";
import { Hex } from "../lib/hex";
import { Writer } from "../sequence/writer";
import { ReplicaId } from "./replicaid";

/** {@link Sent} {@link Owner} */
export class ReplicaName {
  constructor(
    readonly id: string,
    readonly key: Uint8Array | undefined,
  ) {}

  static decode(this: void, input: string): ReplicaName | undefined {
    const [id = "", key, ...rest] = input.split(".");
    if (rest.length > 0 || ReplicaId.decode(id) === undefined) return undefined;
    if (key === undefined) return new ReplicaName(id, undefined);
    const bytes = /^[0-9a-f]{64}$/.test(key) ? Hex.decode(key) : undefined;
    return bytes === undefined ? undefined : new ReplicaName(id, bytes);
  }

  /** {@link Sent} */
  static held(this: void, input: string): ReplicaName {
    const name = ReplicaName.decode(input);
    if (name === undefined) throw replicaRefused();
    return name;
  }

  /** {@link Owner} */
  get writer(): Writer {
    return Writer.owner(this.id, this.key);
  }
}
