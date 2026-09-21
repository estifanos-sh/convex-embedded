import { describe, expect, test } from "vitest";

import plugin from "../../../../config/lint";

type LintNode = Record<string, unknown>;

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
  test("stops a module inside src from importing a package entrypoint", () => {
    const reports = run(
      "root-terminal",
      `${repoRoot}/packages/embedded/src/runtime/field.ts`,
      (v) => {
        v.ImportDeclaration?.({ source: { value: "../schema" } });
      },
    );
    expect(reports).toHaveLength(1);
    expect(reports[0]).toContain("package entrypoint");
  });

  test("leaves an import of a nested implementation module alone", () => {
    const reports = run(
      "root-terminal",
      `${repoRoot}/packages/embedded/src/runtime/field.ts`,
      (v) => {
        v.ImportDeclaration?.({ source: { value: "../schema/define" } });
      },
    );
    expect(reports).toHaveLength(0);
  });
});
