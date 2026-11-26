import { Decoded } from "../client/decoded";
import { Reader } from "../lib/reader";
import type { RowShape } from "./row-shape";
import { Rows } from "./rows";

/**
 * How a host turns what the store answers into JavaScript: a page's rows into documents, and one
 * encoded value, a call's result or a watch's answer or puts, into the value with each string
 * that begins `http` and holds `marker` spotted where it stands. Each runs the one way its engine
 * runs fastest.
 */
export interface Decoder {
  decode(shape: RowShape, bytes: Uint8Array): Rows;
  value(bytes: Uint8Array, marker: string): Decoded;
}

/**
 * The rows decoded in JavaScript, about 1 µs a 700-byte Linear row on V8 and JavaScriptCore
 * (`audit/rust-client-spike.md`), where nothing that crosses to the artifact and back is faster.
 */
export class ScriptDecoder implements Decoder {
  decode(shape: RowShape, bytes: Uint8Array): Rows {
    return Rows.decode(shape, bytes);
  }

  value(bytes: Uint8Array, marker: string): Decoded {
    const input = new Reader(bytes, (text) => text.startsWith("http") && text.includes(marker));
    const value = input.value();
    input.finish();
    return new Decoded(value, input.spots);
  }
}
