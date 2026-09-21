import { describe, expect, test } from "vitest";

import { BrowserClient } from "../../src/browser/client";
import { EmbeddedClient } from "../../src/runtime/client";

describe("browser surface", () => {
  test("exports the platform client with only the doc write surface", () => {
    expect(typeof BrowserClient).toBe("function");
    // `doc` opens one declared collaborative field, so it is a function rather than the
    // document-reading namespace this guards against; `rev` and `sync` stay absent entirely.
    expect(typeof EmbeddedClient.prototype.doc).toBe("function");
    expect("rev" in EmbeddedClient.prototype).toBe(false);
    expect("sync" in EmbeddedClient.prototype).toBe(false);
    expect(typeof EmbeddedClient.prototype.watch).toBe("function");
    expect("setAuth" in EmbeddedClient.prototype).toBe(false);
    expect("connectionState" in EmbeddedClient.prototype).toBe(false);
  });
});
