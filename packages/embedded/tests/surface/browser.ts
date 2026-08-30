import { describe, expect, test } from "vitest";

import { ConvexEmbeddedClient } from "../../src/browser/client";
import { EmbeddedClient } from "../../src/runtime/client";

describe("v5 browser surface", () => {
  test("exports the platform client without legacy write surfaces", () => {
    expect(typeof ConvexEmbeddedClient).toBe("function");
    // `doc` opens one declared collaborative field, so it is a function rather than the
    // document-reading namespace this guards against; `rev` and `sync` stay absent entirely.
    expect(typeof EmbeddedClient.prototype.doc).toBe("function");
    expect("rev" in EmbeddedClient.prototype).toBe(false);
    expect("sync" in EmbeddedClient.prototype).toBe(false);
    expect(typeof EmbeddedClient.prototype.setAuth).toBe("function");
    expect(typeof EmbeddedClient.prototype.clearAuth).toBe("function");
    expect(typeof EmbeddedClient.prototype.connectionState).toBe("function");
  });
});
