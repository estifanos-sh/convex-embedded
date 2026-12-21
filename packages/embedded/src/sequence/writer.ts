import type { Id } from "./id";
import { Hasher, Hex } from "../lib/digest";
import { Domain } from "../lib/domain";
import { Tie } from "./chunk/tie";
import type {
  Owner,
  Writer as WriterLaw,
  Named,
  Prefix,
} from "../../../../docs/spec/fields/ids.yaml";
import type { Cycle } from "../../../../docs/spec/fields/conflicts.yaml";
import type { Head } from "../../../../docs/spec/fields/merge.yaml";

export const WRITER = 17;
/** {@link WriterLaw} */
export const REPLICA = 0x03;
/** {@link WriterLaw} */
export const DEPLOYMENT = 0x02;

export class Writer {
  readonly hex: string;
  #tie: Tie | undefined;

  constructor(readonly bytes: Uint8Array) {
    this.hex = Hex.encode(bytes);
  }

  /** {@link Named} */
  get tie(): Tie {
    this.#tie ??= Tie.decode(this.bytes, 1);
    return this.#tie;
  }

  /** {@link Prefix} */
  get prefix(): string {
    return Hex.encode(new Hasher(Domain.ID_PREFIX).bytes(this.bytes).finish().subarray(0, 8));
  }

  /** {@link Owner} */
  static replica(replica: string): Writer {
    return Writer.#digested(REPLICA, new Hasher(Domain.AUTHOR).text(replica).finish());
  }

  /** {@link Owner} */
  static owner(replica: string, key: Uint8Array | undefined): Writer {
    return key === undefined ? Writer.replica(replica) : Writer.keyed(key, Writer.commit(replica));
  }

  /** {@link Owner} */
  static commit(replica: string): Uint8Array {
    return new Hasher(Domain.AUTHOR).text("commit").text(replica).finish();
  }

  /** {@link Owner} */
  static keyed(key: Uint8Array, commit: Uint8Array): Writer {
    return Writer.#digested(
      REPLICA,
      new Hasher(Domain.AUTHOR).text("keyed").fixed(key).fixed(commit).finish(),
    );
  }

  /** {@link WriterLaw} */
  static deployment(): Writer {
    const bytes = new Uint8Array(WRITER);
    bytes[0] = DEPLOYMENT;
    return new Writer(bytes);
  }

  /** {@link Head} */
  static head(writer: Writer, counter: number): Writer {
    const at = new Uint8Array(8);
    new DataView(at.buffer).setBigUint64(0, BigInt(counter));
    return Writer.#digested(
      DEPLOYMENT,
      new Hasher(Domain.AUTHOR).text("head").bytes(writer.bytes).fixed(at).finish(),
    );
  }

  /** {@link Cycle} */
  static revert(key: Id): Writer {
    return Writer.#digested(
      DEPLOYMENT,
      new Hasher(Domain.AUTHOR).text("revert").bytes(key.bytes).finish(),
    );
  }

  /** {@link WriterLaw} */
  static #digested(kind: number, digest: Uint8Array): Writer {
    const bytes = new Uint8Array(WRITER);
    bytes[0] = kind;
    bytes.set(digest.subarray(0, 16), 1);
    return new Writer(bytes);
  }

  static decode(bytes: Uint8Array): Writer | undefined {
    return bytes.length === WRITER ? new Writer(bytes.slice()) : undefined;
  }

  equals(other: Writer): boolean {
    return this.hex === other.hex;
  }
}
