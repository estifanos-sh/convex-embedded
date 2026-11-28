/**
 * The writers the deployment's own runs of a field mint under: `0x02 ‖ H(author, lp(kind) ‖
 * lp(field) ‖ …)[..16]`, as `Writer.head` derives a Head's, so none equals a
 * replica's writer (namespace `0x03`) or another kind's. A seed needs no writer: its keys are the
 * incarnation's own run, a pure function of the value (build4.md §8).
 */
import { Hasher } from "../../lib/digest";
import { Domain } from "../../lib/domain";
import { Writer, WRITER } from "../../sequence/id";
import type { Version } from "./version";
import type { Deployed } from "../../../../../docs/spec/fields/ids.yaml";

const DEPLOYMENT = 0x02;

const derived = (hasher: Hasher): Writer => {
  const bytes = new Uint8Array(WRITER);
  bytes[0] = DEPLOYMENT;
  bytes.set(hasher.finish().subarray(0, 16), 1);
  return new Writer(bytes);
};

/** {@link Deployed}: the writers of one field's deployment runs. */
export class Authors {
  constructor(private readonly field: string) {}

  /** The field's hosted writer, whose counter is `hosted:{field}`'s (build3.md §6). */
  get hosted(): Writer {
    return derived(new Hasher(Domain.AUTHOR).text("hosted").text(this.field));
  }

  /** The writer an outside write's adoption mints under, from counter 0: a pure function of the
   * control's version and the row value's digest, so every reader in the window mints the same
   * keys and two values never share one (build5.md §2.2). `again`: its place in the adoption's
   * chain, each past the first hashing it too, so the first is `Writer::adopt`'s
   * (`crates/sequence/src/id.rs`), which a device's first state seeds under. */
  adopt(version: Version, digest: string, again = 0): Writer {
    const hasher = new Hasher(Domain.AUTHOR)
      .text("adopt")
      .text(this.field)
      .text(`${version.counter}`)
      .text(version.nonce)
      .text(digest);
    return derived(again === 0 ? hasher : hasher.text(`${again}`));
  }
}
