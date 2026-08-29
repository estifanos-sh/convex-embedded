/**
 * Repository lint rules that need an AST rather than a regex.
 *
 * @remarks
 * These replace hand-rolled scanners in `scripts/style.ts`. A text scan cannot tell an aliased
 * `const t = setTimeout` from a mention inside a comment, so it both missed real violations and
 * counted prose as one. The rules below see the parsed program, so an alias, a computed member
 * access, and a bare reference are all the same thing, and a comment is not a reference at all.
 */
import { existsSync } from "node:fs";
import { dirname, resolve } from "node:path";
import { fileURLToPath } from "node:url";

/** An AST node as a visitor sees it; only the fields a given rule reads are ever present. */
export type LintNode = Record<string, unknown>;

export interface LintRuleContext {
  filename: string;
  report(report: { message: string; node?: unknown }): void;
}

export interface LintRule {
  create(context: LintRuleContext): Record<string, (node: LintNode) => void>;
  meta: { docs: { description: string }; type: string };
}

/**
 * Files that still arm a platform timer directly.
 *
 * A ratchet, not an exemption list: a file missing from it fails, and an entry that no longer arms
 * a timer fails too, so the set can only shrink. Until it is empty, a simulated clock cannot drive
 * these paths, which is what keeps an interleaving test honest rather than merely green.
 */
const RAW_SCHEDULER_FILES = new Set([
  "packages/embedded/src/browser/client.ts",
  "packages/embedded/src/browser/coordinator/runtime.ts",
  "packages/embedded/src/browser/coordinator/leader.ts",
  "packages/embedded/src/browser/opfs.ts",
  "packages/embedded/src/browser/proxy.ts",
  "packages/embedded/src/browser/recovery.ts",
  "packages/embedded/src/browser/runtime.ts",
  "packages/embedded/src/runtime/client.ts",
  "packages/embedded/src/devtools/core/source.ts",
  "packages/embedded/src/devtools/sink.ts",
  "packages/embedded/src/runtime/scheduler.ts",
]);

/** The one module allowed to reach a platform timer; everything else schedules through it. */
const SEAM = "packages/embedded/src/lib/time.ts";

const TIMERS = new Set(["setTimeout", "setInterval"]);

// This plugin lives at <repo>/packages/embedded/lint/, so the root is three levels up. Deriving it
// rather than pattern-matching the path keeps files outside packages/embedded (convex/, demos/)
// resolvable against the same allowlists.
const repoDir = fileURLToPath(new URL("../../..", import.meta.url)).replace(/\/$/, "");

function repoRelative(filename: string): string {
  const path = filename.replaceAll("\\", "/");
  return path.startsWith(`${repoDir}/`) ? path.slice(repoDir.length + 1) : path;
}

// The per-file staleness check only fires for files the linter visits, so an entry naming a file
// that was moved or deleted would never be reported. Fail loudly at load instead.
for (const entry of [...RAW_SCHEDULER_FILES, SEAM]) {
  if (!existsSync(resolve(repoDir, entry))) {
    throw new Error(`lint registry names a file that does not exist: ${entry}`);
  }
}

/** Reads a string field from a node, or `undefined` when the node does not carry one. */
function text(node: LintNode | undefined, field: string): string | undefined {
  const value = node?.[field];
  return typeof value === "string" ? value : undefined;
}

/** Reads a nested node, so `node.source.value` narrows in one step rather than three. */
function child(node: LintNode | undefined, field: string): LintNode | undefined {
  const value = node?.[field];
  return typeof value === "object" && value !== null ? (value as LintNode) : undefined;
}

/** A `typeof setTimeout` position declares a type and cannot arm anything. */
function inTypePosition(node: LintNode): boolean {
  for (let parent = child(node, "parent"); parent; parent = child(parent, "parent")) {
    const type = text(parent, "type");
    if (type === "TSTypeQuery" || type === "TSTypeReference") return true;
    if (type === "CallExpression" || type === "VariableDeclarator") return false;
  }
  return false;
}

const noPlatformTimer: LintRule = {
  create(context): Record<string, (node: LintNode) => void> {
    const file = repoRelative(context.filename);
    if (!file.startsWith("packages/embedded/src/") || file === SEAM) return {};
    const registered = RAW_SCHEDULER_FILES.has(file);
    let armed = false;

    return {
      Identifier(node) {
        const name = text(node, "name");
        if (name === undefined || !TIMERS.has(name) || inTypePosition(node)) return;
        armed = true;
        if (registered) return;
        context.report({
          message: `${name} is banned; defer through getScheduler() so a test can drive time`,
          node,
        });
      },
      "Program:exit"(node) {
        if (registered && !armed) {
          context.report({
            message:
              "no longer arms a platform timer; drop it from RAW_SCHEDULER_FILES so the ratchet holds",
            node,
          });
        }
      },
    };
  },
  meta: {
    docs: { description: "Schedule deferred work through the injectable scheduler seam." },
    type: "problem",
  },
};

/**
 * Modules allowed to read a wall clock or a raw time origin.
 *
 * Each is a sanctioned time source or the shim that replaces one: `lib/entropy.ts` reassigns
 * `Date.now` for a deterministic mutation replay, which is the opposite of an unguarded read.
 */
const RAW_TIME_FILES = new Set([
  "convex/time.ts",
  "packages/embedded/src/component/time.ts",
  "packages/embedded/src/lib/entropy.ts",
  "packages/embedded/tests/fixture/convex/time.ts",
  "packages/embedded/tests/testkit/time.ts",
]);

const noRawTime: LintRule = {
  create(context): Record<string, (node: LintNode) => void> {
    const file = repoRelative(context.filename);
    if (RAW_TIME_FILES.has(file) || file.includes("/_generated/")) return {};
    return {
      MemberExpression(node) {
        const object = text(child(node, "object"), "name");
        const property =
          text(child(node, "property"), "name") ?? text(child(node, "property"), "value");
        const banned =
          (object === "Date" && property === "now") ||
          (object === "performance" && property === "timeOrigin");
        if (!banned) return;
        context.report({
          message: `direct ${object}.${property} reads are banned; absolute time is the storage HLC, elapsed time is getTimerTime()`,
          node,
        });
      },
    };
  },
  meta: {
    docs: { description: "Read time through the sanctioned clock rather than the wall clock." },
    type: "problem",
  },
};

const SRC = "packages/embedded/src";

/**
 * A root `.ts` file under `src/` is a published entrypoint, not a shared module.
 *
 * @remarks
 * Keeping them terminal is what makes them trustworthy as pure faces: if nothing inside the
 * package can import one, whatever accretes there serves consumers only, and the surface lane
 * pins it. Once an internal module imports a barrel, the barrel is load-bearing and the boundary
 * it was meant to describe stops being real.
 */
const rootTerminal: LintRule = {
  create(context): Record<string, (node: LintNode) => void> {
    const file = repoRelative(context.filename);
    // Only modules *inside* a subdirectory of src/ are constrained; root files may import freely.
    if (!file.startsWith(`${SRC}/`) || file.split("/").length <= 4) return {};

    const check = (node: LintNode, specifier: string | undefined) => {
      if (specifier === undefined || !specifier.startsWith(".")) return;
      const target = repoRelative(resolve(repoDir, dirname(file), specifier));
      if (!target.startsWith(`${SRC}/`)) return;
      const rest = target.slice(SRC.length + 1);
      if (rest.includes("/")) return;
      context.report({
        message: `${rest} is a package entrypoint, not a shared module; import the implementation it re-exports instead`,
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
    docs: { description: "Package entrypoints are exits, never shared modules." },
    type: "problem",
  },
};

const plugin: { meta: { name: string }; rules: Record<string, LintRule> } = {
  meta: { name: "embedded" },
  rules: {
    "no-platform-timer": noPlatformTimer,
    "no-raw-time": noRawTime,
    "root-terminal": rootTerminal,
  },
};

export default plugin;
