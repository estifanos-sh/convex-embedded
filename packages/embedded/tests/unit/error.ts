import { describe, expect, expectTypeOf, test } from "vitest";

import {
  EMBEDDED_CONNECTION_ERROR_CODES,
  EMBEDDED_ERROR_CODES,
  EMBEDDED_NARROWER_CONNECTION_ERROR_CODES,
  EMBEDDED_RESIDUAL_ERROR_CODES,
  EmbeddedClosedError,
  EmbeddedError,
  EmbeddedHostedDependencyError,
  EmbeddedOfflineError,
  EmbeddedUnsupportedError,
  embeddedError,
  type EmbeddedErrorCode,
  EMBEDDED_SETTLEMENT_CODES,
  type EmbeddedSettlementCode,
} from "../../src/lib/error";
import { deserializeError, serializeError } from "../../src/browser/protocol";
import type { EmbeddedConnectionErrorCode } from "../../src/runtime/client";

const CONTRACT_CODES: EmbeddedErrorCode[] = [
  "EMBEDDED_CLOSED",
  "EMBEDDED_NOT_OPEN",
  "EMBEDDED_OPEN_MISMATCH",
  "EMBEDDED_OFFLINE",
  "EMBEDDED_DEPENDENCY_FAILED",
  "EMBEDDED_PROTOCOL_MISMATCH",
  "EMBEDDED_STORAGE",
  "EMBEDDED_RUNTIME",
  "EMBEDDED_REPLICATION",
  "EMBEDDED_DESYNC",
  "EMBEDDED_UNSUPPORTED",
];

const SETTLEMENT_CODES: EmbeddedSettlementCode[] = [
  "EMBEDDED_CONFLICT",
  "EMBEDDED_REJECTED",
  "EMBEDDED_DIVERGENCE",
];

describe("embedded error registry", () => {
  test("registers every stable contract code with a meaning", () => {
    expect(Object.keys(EMBEDDED_ERROR_CODES).sort()).toEqual([...CONTRACT_CODES].sort());
    for (const code of CONTRACT_CODES) {
      expect(EMBEDDED_ERROR_CODES[code].length).toBeGreaterThan(0);
    }
  });

  test("constructs every thrown code, including the Rust-originated storage path", () => {
    for (const code of CONTRACT_CODES) {
      const error = new EmbeddedError(code);
      expect(error).toBeInstanceOf(Error);
      expect(error.code).toBe(code);
      expect(error.message).toBe(EMBEDDED_ERROR_CODES[code]);
      expect(embeddedError(error, code)).toBe(error);
    }
    expect(new EmbeddedError("EMBEDDED_STORAGE").code).toBe("EMBEDDED_STORAGE");
  });

  test("keeps terminal settlement codes out of thrown errors", () => {
    expect(Object.keys(EMBEDDED_SETTLEMENT_CODES).sort()).toEqual([...SETTLEMENT_CODES].sort());
    for (const code of SETTLEMENT_CODES) {
      expect(EMBEDDED_SETTLEMENT_CODES[code].length).toBeGreaterThan(0);
      expect(code in EMBEDDED_ERROR_CODES).toBe(false);
    }
  });

  test("public subclasses carry their contract code and stable name", () => {
    const offline = new EmbeddedOfflineError();
    expect(offline.code).toBe("EMBEDDED_OFFLINE");
    expect(offline.name).toBe("ConvexEmbeddedOfflineError");
    expect(embeddedError(offline)).toBe(offline);

    const dependency = new EmbeddedHostedDependencyError();
    expect(dependency.code).toBe("EMBEDDED_DEPENDENCY_FAILED");
    expect(dependency.name).toBe("ConvexEmbeddedHostedDependencyError");

    const closed = new EmbeddedClosedError();
    expect(closed.code).toBe("EMBEDDED_CLOSED");

    const unsupported = new EmbeddedUnsupportedError();
    expect(unsupported.code).toBe("EMBEDDED_UNSUPPORTED");
  });

  test("omits values and narrows by code", () => {
    const error = new EmbeddedError("EMBEDDED_STORAGE");
    expect(embeddedError(error, "EMBEDDED_OFFLINE")).toBe(undefined);
    expect(embeddedError(new Error("plain"))).toBe(undefined);
  });

  test("derives every connection code from the registry", () => {
    expectTypeOf<EmbeddedConnectionErrorCode>().toEqualTypeOf<
      (typeof EMBEDDED_CONNECTION_ERROR_CODES)[number]
    >();
    expectTypeOf<EmbeddedConnectionErrorCode>().toExtend<EmbeddedErrorCode>();
    for (const code of EMBEDDED_CONNECTION_ERROR_CODES) {
      expect(code in EMBEDDED_ERROR_CODES).toBe(true);
    }
  });

  test("closes both connection lifecycles on their two residual dispositions", () => {
    expect([...EMBEDDED_RESIDUAL_ERROR_CODES]).toEqual([
      "EMBEDDED_RUNTIME",
      "EMBEDDED_REPLICATION",
    ]);
    for (const code of EMBEDDED_RESIDUAL_ERROR_CODES) {
      expect(EMBEDDED_CONNECTION_ERROR_CODES).toContain(code);
      expect(EMBEDDED_NARROWER_CONNECTION_ERROR_CODES).not.toContain(code);
    }
    expect(new Set(EMBEDDED_CONNECTION_ERROR_CODES).size).toBe(
      EMBEDDED_CONNECTION_ERROR_CODES.length,
    );
  });

  test("preserves typed embedded codes across the browser worker boundary", () => {
    const source = new EmbeddedError(
      "EMBEDDED_STORAGE",
      "[convex-embedded:EMBEDDED_STORAGE] preserved",
    );
    const roundtrip = deserializeError(serializeError(source));
    expect(embeddedError(roundtrip, "EMBEDDED_STORAGE")).toBe(roundtrip);
    expect(roundtrip.message).toBe(source.message);
  });
});
