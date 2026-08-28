/**
 * Repository lint rules that need an AST rather than a regex.
 *
 * @remarks
 * These replace hand-rolled scanners in `scripts/style.ts`. A text scan cannot tell an aliased
 * `const t = setTimeout` from a mention inside a comment, so it both missed real violations and
 * counted prose as one. The rules below see the parsed program, so an alias, a computed member
 * access, and a bare reference are all the same thing, and a comment is not a reference at all.
 */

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
  "packages/embedded/src/client.ts",
  "packages/embedded/src/devtools/core/source.ts",
  "packages/embedded/src/devtools/sink.ts",
  "packages/embedded/src/runtime/scheduler.ts",
]);

/** The one module allowed to reach a platform timer; everything else schedules through it. */
const SEAM = "packages/embedded/src/lib/time.ts";

const TIMERS = new Set(["setTimeout", "setInterval"]);

function repoRelative(filename) {
  return filename.replaceAll("\\", "/").split("/packages/embedded/").length > 1
    ? `packages/embedded/${filename.replaceAll("\\", "/").split("/packages/embedded/").pop()}`
    : filename.replaceAll("\\", "/");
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

export default {
  meta: { name: "embedded" },
  rules: { "no-platform-timer": noPlatformTimer },
};
