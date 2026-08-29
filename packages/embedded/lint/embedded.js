/**
 * Repository lint rules that need an AST rather than a regex.
 *
 * @remarks
 * These replace hand-rolled scanners in `scripts/style.ts`. A text scan cannot tell an aliased
 * `const t = setTimeout` from a mention inside a comment, so it both missed real violations and
 * counted prose as one. The rules below see the parsed program, so an alias, a computed member
 * access, and a bare reference are all the same thing, and a comment is not a reference at all.
 */
import { fileURLToPath } from "node:url";

/**
 * Files that still arm a platform timer directly.
 *
 * A ratchet, not an exemption list: a file missing from it fails, and an entry that no longer arms
 * a timer fails too, so the set can only shrink. Until it is empty, a simulated clock cannot drive
 * these paths, which is what keeps an interleaving test honest rather than merely green.
 */
const RAW_SCHEDULER_FILES = new Set([
  "packages/embedded/src/browser/client.ts",
  "packages/embedded/src/browser/coordinator.ts",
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

function repoRelative(filename) {
  const path = filename.replaceAll("\\", "/");
  return path.startsWith(`${repoDir}/`) ? path.slice(repoDir.length + 1) : path;
}

/** A `typeof setTimeout` position declares a type and cannot arm anything. */
function inTypePosition(node) {
  for (let parent = node.parent; parent; parent = parent.parent) {
    if (parent.type === "TSTypeQuery" || parent.type === "TSTypeReference") return true;
    if (parent.type === "CallExpression" || parent.type === "VariableDeclarator") return false;
  }
  return false;
}

const noPlatformTimer = {
  create(context) {
    const file = repoRelative(context.filename ?? context.getFilename?.() ?? "");
    if (!file.startsWith("packages/embedded/src/") || file === SEAM) return {};
    const registered = RAW_SCHEDULER_FILES.has(file);
    let armed = false;

    return {
      Identifier(node) {
        if (!TIMERS.has(node.name) || inTypePosition(node)) return;
        armed = true;
        if (registered) return;
        context.report({
          message: `${node.name} is banned; defer through getScheduler() so a test can drive time`,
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

const noRawTime = {
  create(context) {
    const file = repoRelative(context.filename ?? context.getFilename?.() ?? "");
    if (RAW_TIME_FILES.has(file) || file.includes("/_generated/")) return {};
    return {
      MemberExpression(node) {
        const object = node.object?.name;
        const property = node.property?.name ?? node.property?.value;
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

export default {
  meta: { name: "embedded" },
  rules: { "no-platform-timer": noPlatformTimer, "no-raw-time": noRawTime },
};
