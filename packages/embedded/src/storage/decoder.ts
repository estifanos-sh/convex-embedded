import type { RowShape } from "./row-shape";
import { Rows } from "./rows";

/** How a host turns a page's rows into documents: the one way its engine runs fastest. */
export interface RowDecoder {
  decode(shape: RowShape, bytes: Uint8Array): Rows;
}

/**
 * The rows decoded in JavaScript, about 1 µs a 700-byte Linear row on V8 and JavaScriptCore
 * (`audit/rust-client-spike.md`), where nothing that crosses to the artifact and back is faster.
 */
export class ScriptDecoder implements RowDecoder {
  decode(shape: RowShape, bytes: Uint8Array): Rows {
    return Rows.decode(shape, bytes);
  }
}
