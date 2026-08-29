/**
 * Types for the repository lint plugin.
 *
 * @remarks
 * The plugin itself is JavaScript because oxlint loads it directly at lint time, before any build
 * step exists to compile it. This declaration is what lets the plugin's own test import it as a
 * module rather than as `any`, so a rule that stops being registered is a type error and not a
 * silently missing check.
 */
export interface LintRuleContext {
  filename: string;
  report(report: { message: string; node?: unknown }): void;
}

/** An AST node as a visitor sees it; only the fields a given rule reads are ever present. */
export type LintNode = Record<string, unknown>;

export interface LintRule {
  create(context: LintRuleContext): Record<string, (node: LintNode) => void>;
  meta: { docs: { description: string }; type: string };
}

declare const plugin: {
  meta: { name: string };
  rules: Record<string, LintRule>;
};

export default plugin;
