import { Hasher } from "../../lib/digest";
import { Domain } from "../../lib/domain";
import { Writer } from "../../sequence/id";

/** The writers the deployment authors under, derived apart from the engine that places them. */
export class Author {
  /** A field's hosted writer: `0x02 ‖ H(author, lp("hosted") ‖ lp(field))[..16]`. */
  static hosted(this: void, field: string): Writer {
    const author = new Hasher(Domain.AUTHOR).text("hosted").text(field).finish();
    const bytes = new Uint8Array(17);
    bytes[0] = 0x02;
    bytes.set(author.subarray(0, 16), 1);
    return new Writer(bytes);
  }
}
