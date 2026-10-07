import * as hegel from "@hegeldev/hegel";
import * as gs from "@hegeldev/hegel/generators";
import { expect, test } from "vitest";

import { Update } from "../../src/merge/frame";
import { Refusal } from "../../src/merge/refusal";
import { settings } from "../testkit/merge/history";

/**
 * Any bytes decode to an update or are refused with a `Refusal` naming why, never another error:
 * a frame whose length prefix names itself is read as far as its bytes go, a checkpoint likewise,
 * and every read past the end is the typed `truncated`.
 */
test("any bytes decode to an update or a typed refusal, never another error", () => {
  hegel.test((tc) => {
    const bytes = Uint8Array.from(tc.draw(gs.binary({ maxSize: 512 })));
    if (bytes.length >= 4 && tc.draw(gs.booleans())) {
      new DataView(bytes.buffer).setUint32(0, bytes.length - tc.draw(gs.sampledFrom([0, 4])));
    }
    try {
      Update.decode(bytes);
    } catch (error) {
      expect(error).toBeInstanceOf(Refusal);
    }
  }, settings(500));
});
