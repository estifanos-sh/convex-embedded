import { dirname, resolve } from "node:path";
import { fileURLToPath } from "node:url";

type LintNode = Record<string, unknown>;

interface LintRuleContext {
  filename: string;
  report(report: { message: string; node?: unknown }): void;
}

interface LintRule {
  create(context: LintRuleContext): Record<string, (node: LintNode) => void>;
  meta: { docs: { description: string }; type: string };
}

const repoDir = fileURLToPath(new URL("..", import.meta.url)).replace(/\/$/, "");
const sourceRoot = "packages/embedded/src";

function text(node: LintNode | undefined, field: string): string | undefined {
  const value = node?.[field];
  return typeof value === "string" ? value : undefined;
}

function child(node: LintNode | undefined, field: string): LintNode | undefined {
  const value = node?.[field];
  return typeof value === "object" && value !== null ? (value as LintNode) : undefined;
}

function repoRelative(filename: string): string {
  const path = filename.replaceAll("\\", "/");
  return path.startsWith(`${repoDir}/`) ? path.slice(repoDir.length + 1) : path;
}

const rootTerminal: LintRule = {
  create(context): Record<string, (node: LintNode) => void> {
    const file = repoRelative(context.filename);
    if (!file.startsWith(`${sourceRoot}/`) || file.split("/").length <= 4) return {};

    const check = (node: LintNode, specifier: string | undefined) => {
      if (specifier === undefined || !specifier.startsWith(".")) return;
      const target = repoRelative(resolve(repoDir, dirname(file), specifier));
      if (!target.startsWith(`${sourceRoot}/`)) return;
      if (target.slice(sourceRoot.length + 1).includes("/")) return;
      context.report({
        message: "A package entrypoint is an exit, never a shared module.",
        node,
      });
    };

    return {
      ImportDeclaration(node) {
        check(node, text(child(node, "source"), "value"));
      },
      ExportNamedDeclaration(node) {
        check(node, text(child(node, "source"), "value"));
      },
      ExportAllDeclaration(node) {
        check(node, text(child(node, "source"), "value"));
      },
    };
  },
  meta: {
    docs: { description: "A package entrypoint is an exit, never a shared module." },
    type: "problem",
  },
};

const plugin: { meta: { name: string }; rules: Record<string, LintRule> } = {
  meta: { name: "embedded" },
  rules: { "root-terminal": rootTerminal },
};

export default plugin;
