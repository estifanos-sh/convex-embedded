import { Decoded } from "../client/decoded";
import { Reader } from "../lib/reader";

/**
 * How a host turns one encoded value the store answers, a call's result or a watch's answer or
 * puts, into JavaScript, with each string that begins `http` and holds `marker` spotted where it
 * stands, the one way its engine runs fastest.
 */
export interface Decoder {
  value(bytes: Uint8Array, marker: string): Decoded;
}

/** The value decoded in JavaScript. */
export class ScriptDecoder implements Decoder {
  value(bytes: Uint8Array, marker: string): Decoded {
    const input = new Reader(bytes, (text) => text.startsWith("http") && text.includes(marker));
    const value = input.value();
    input.finish();
    return new Decoded(value, input.spots);
  }
}
