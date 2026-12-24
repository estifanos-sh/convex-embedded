import { Hasher, Hex } from "../../lib/digest";
import { Domain } from "../../lib/domain";
import { DEPLOYMENT, WRITER, Writer } from "../../sequence/writer";
import type { Version } from "./version";
import type { Deployed, Writer as WriterLaw } from "../../../../../docs/spec/fields/ids.yaml";
import type { Reseeded } from "../../../../../docs/spec/fields/log.yaml";

const derived = (hasher: Hasher): Writer => {
  const bytes = new Uint8Array(WRITER);
  bytes[0] = DEPLOYMENT;
  bytes.set(hasher.finish().subarray(0, 16), 1);
  return new Writer(bytes);
};

/** {@link Deployed} */
export class Authors {
  constructor(private readonly field: string) {}

  /** {@link WriterLaw} */
  static deployed(this: void, writer: string): boolean {
    return Hex.decode(writer)?.[0] === DEPLOYMENT;
  }

  get hosted(): Writer {
    return derived(new Hasher(Domain.AUTHOR).text("hosted").text(this.field));
  }

  /** {@link Deployed} {@link Reseeded} */
  adopt(version: Version, digest: string, again = 0): Writer {
    const hasher = new Hasher(Domain.AUTHOR)
      .text("adopt")
      .text(`${version.counter}`)
      .text(version.nonce)
      .text(digest);
    return derived(again === 0 ? hasher : hasher.text(`${again}`));
  }
}
