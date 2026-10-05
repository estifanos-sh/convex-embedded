import * as hegel from "@hegeldev/hegel";
import * as gs from "@hegeldev/hegel/generators";
import { expect, test } from "vitest";

import { base64, base64url, unbase64, unbase64url } from "../../src/lib/base64";
import { EmbeddedInvalidArgumentError } from "../../src/lib/error";
import { settings } from "../testkit/merge/history";

const DIGIT = "[A-Za-z0-9+/]";
const STANDARD = new RegExp(`^(${DIGIT}{4})*(${DIGIT}{2}==|${DIGIT}{3}=)?$`);

const bytes = gs.binary({ maxSize: 40 }).map((drawn) => Uint8Array.from(drawn));
const nearly = gs.sampledFrom(["A", "z", "0", "+", "/", "=", "-", "_", "\u007f", "é", " "]);

test("base64 writes what the platform writes, and reads it back", () => {
  hegel.test((tc) => {
    const drawn = tc.draw(bytes);
    const encoded = base64(drawn);
    expect(encoded).toBe(Buffer.from(drawn).toString("base64"));
    expect(unbase64(encoded)).toEqual(drawn);
  }, settings(200));
});

/**
 * A string is read exactly when it is standard padded base64, and then as the platform reads it;
 * every other string, a valid one with any character replaced, inserted or removed included, is
 * refused as invalid.
 */
test("unbase64 reads standard base64 as the platform does and refuses everything else", () => {
  hegel.test((tc) => {
    const valid = Array.from(base64(tc.draw(bytes)));
    const edits = tc.draw(gs.integers({ minValue: 0, maxValue: 2 }));
    for (let edit = 0; edit < edits; edit += 1) {
      const at = tc.draw(gs.integers({ minValue: 0, maxValue: valid.length }));
      const kind = tc.draw(gs.sampledFrom(["replace", "insert", "remove"] as const));
      if (kind === "insert") valid.splice(at, 0, tc.draw(nearly));
      else if (at < valid.length)
        valid.splice(at, 1, ...(kind === "replace" ? [tc.draw(nearly)] : []));
    }
    const value = valid.join("");
    if (STANDARD.test(value))
      expect(unbase64(value)).toEqual(Uint8Array.from(Buffer.from(value, "base64")));
    else expect(() => unbase64(value)).toThrow(EmbeddedInvalidArgumentError);
  }, settings(400));
});

test("base64url writes the platform's URL-safe unpadded form of a text's UTF-8, and reads it back", () => {
  hegel.test((tc) => {
    const text = tc.draw(gs.text({ maxSize: 24 }));
    const encoded = base64url(text);
    expect(encoded).toBe(Buffer.from(text, "utf8").toString("base64url"));
    expect(unbase64url(encoded)).toBe(new TextDecoder().decode(new TextEncoder().encode(text)));
  }, settings(200));
});
