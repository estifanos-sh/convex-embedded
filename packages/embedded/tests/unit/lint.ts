import { describe, expect, test } from "vitest";

import plugin, { type LintNode } from "../../lint/embedded.js";

/**
 * A broken plugin is worse than a missing one: oxlint reports "Failed to load JS plugin", carries
 * on, and the run still passes. Every rule in it silently stops enforcing while the gate stays
 * green — which happened, and is why importing the plugin here is itself the first assertion.
 */
function run(
  ruleName: string,
  filename: string,
  visit: (visitors: Record<string, (node: LintNode) => void>) => void,
): string[] {
  const rule = plugin.rules[ruleName];
  if (!rule) throw new Error(`no such rule: ${ruleName}`);
  const messages: string[] = [];
  visit(rule.create({ filename, report: ({ message }) => messages.push(message) }));
  return messages;
}

const repoRoot = new URL("../../../../", import.meta.url).pathname.replace(/\/$/, "");

describe("repository lint plugin", () => {
  test("registers every rule the lint config enables", () => {
    expect(plugin.meta.name).toBe("embedded");
    // Keep in step with `lint.rules` in vite.config.ts; a rule enabled there but absent here is a
    // rule oxlint will refuse, and one present but not enabled is a rule that never runs.
    expect(Object.keys(plugin.rules).sort()).toEqual([
      "no-platform-timer",
      "no-raw-time",
      "root-terminal",
    ]);
  });

  test("bans a platform timer in a file that is not on the ratchet", () => {
    const reports = run(
      "no-platform-timer",
      `${repoRoot}/packages/embedded/src/crdt/text.ts`,
      (v) => {
        v.Identifier?.({ name: "setTimeout", parent: undefined });
        v["Program:exit"]?.({});
      },
    );
    expect(reports).toHaveLength(1);
    expect(reports[0]).toContain("getScheduler()");
  });

  test("allows the seam itself to reach a platform timer", () => {
    const reports = run(
      "no-platform-timer",
      `${repoRoot}/packages/embedded/src/lib/time.ts`,
      (v) => {
        v.Identifier?.({ name: "setTimeout", parent: undefined });
      },
    );
    expect(reports).toHaveLength(0);
  });

  test("reports a ratchet entry that no longer arms a timer", () => {
    const reports = run(
      "no-platform-timer",
      `${repoRoot}/packages/embedded/src/runtime/client.ts`,
      (v) => {
        v["Program:exit"]?.({});
      },
    );
    expect(reports).toHaveLength(1);
    expect(reports[0]).toContain("drop it from RAW_SCHEDULER_FILES");
  });

  test("bans a wall-clock read outside the sanctioned time modules", () => {
    const reports = run("no-raw-time", `${repoRoot}/packages/embedded/src/crdt/text.ts`, (v) => {
      v.MemberExpression?.({ object: { name: "Date" }, property: { name: "now" } });
    });
    expect(reports).toHaveLength(1);
    expect(reports[0]).toContain("storage HLC");
  });

  test("allows the entropy shim to reassign the wall clock", () => {
    const reports = run("no-raw-time", `${repoRoot}/packages/embedded/src/lib/entropy.ts`, (v) => {
      v.MemberExpression?.({ object: { name: "Date" }, property: { name: "now" } });
    });
    expect(reports).toHaveLength(0);
  });

  test("stops a module inside src from importing a package entrypoint", () => {
    const reports = run("root-terminal", `${repoRoot}/packages/embedded/src/crdt/text.ts`, (v) => {
      v.ImportDeclaration?.({ source: { value: "../schema" } });
    });
    expect(reports).toHaveLength(1);
    expect(reports[0]).toContain("package entrypoint");
  });

  test("leaves an import of a nested implementation module alone", () => {
    const reports = run("root-terminal", `${repoRoot}/packages/embedded/src/crdt/text.ts`, (v) => {
      v.ImportDeclaration?.({ source: { value: "../schema/define" } });
    });
    expect(reports).toHaveLength(0);
  });
});
