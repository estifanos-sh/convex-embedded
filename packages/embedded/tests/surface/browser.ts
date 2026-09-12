import { describe, expect, test } from "vitest";

import { ConvexEmbeddedClient } from "../../src/browser/client";
import { EmbeddedClient } from "../../src/runtime/client";
import { browserProject } from "../config/browser";
import { webkitProject } from "../config/webkit";

describe("browser surface", () => {
  test("serializes browser projects that share a persistent store identity", () => {
    expect(browserProject.test.fileParallelism).toBe(false);
    expect(webkitProject.test.fileParallelism).toBe(false);
  });

  test("exports the platform client with only the doc write surface", () => {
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
