import { Decoded } from "../client/decoded";
import { Reader } from "../lib/reader";
import type { Crossed } from "../../../../docs/spec/runtime/port.yaml";

/** {@link Crossed} */
export interface Decoder {
  value(bytes: Uint8Array, marker: string): Decoded;
}

/** {@link Crossed} */
export class ScriptDecoder implements Decoder {
  value(bytes: Uint8Array, marker: string): Decoded {
    const input = new Reader(bytes, (text) => text.startsWith("http") && text.includes(marker));
    const value = input.value();
    input.finish();
    return new Decoded(value, input.spots);
  }
}
