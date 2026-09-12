/**
 * The document a set of delivered groups materializes to, container by container.
 *
 * Its own module so that the observation of each kind can import the shared state helpers without
 * `state.ts` importing back: an orchestrator with no backward edge, rather than a cycle broken by
 * dynamic import at the cost of making every read asynchronous.
 */

import { locatedOperations, visibleOperations, type ContainerKind } from "./engine.js";
import {
  observeCount,
  observeMap,
  observeRegister,
  observeSequence,
  observeSet,
  observeTree,
} from "./observe.js";
import {
  activeContainers,
  deriveCoverage,
  field,
  referencesAreActive,
  scoped,
  type Scenario,
} from "./state.js";
import { observeText } from "./text.js";

/**
 * The state one delivery produces, per container.
 *
 * Containers are emitted only while active, so a dynamic container whose publication lost — or was
 * never delivered — contributes nothing rather than appearing detached from any root.
 */
export const materialize = (
  scenario: Scenario,
  delivery: readonly string[],
): Record<string, unknown> => {
  const coverage = deriveCoverage(scenario);
  const delivered = visibleOperations(
    { epoch: scenario.epoch, groups: scenario.groups },
    delivery,
  ).located;
  // Hidden operations included: text reads its topology from this, because a hidden scalar still
  // anchors the ones inserted after it.
  const reached = locatedOperations({ epoch: scenario.epoch, groups: scenario.groups }, delivery);
  const active = activeContainers(scenario, delivered, coverage);

  const kinds = new Map<string, ContainerKind>(
    scenario.containers.map((container) => [container.id, container.kind]),
  );
  for (const item of delivered) {
    if (item.operation.type !== "containerCreate") continue;
    if (active.has(item.operation.id)) {
      kinds.set(item.operation.id, field<ContainerKind>(item.operation, "kind"));
    }
  }

  const operations = delivered.filter((item) => referencesAreActive(item.operation, active));
  const output: Record<string, unknown> = {};
  for (const [id, kind] of kinds) {
    if (!active.has(id)) continue;
    const own = scoped(operations, id);
    output[id] =
      kind === "register"
        ? observeRegister(own)
        : kind === "count"
          ? observeCount(own)
          : kind === "set"
            ? observeSet(own, coverage)
            : kind === "map"
              ? observeMap(own, coverage)
              : kind === "sequence"
                ? observeSequence(own)
                : kind === "tree"
                  ? observeTree(own)
                  : observeText(scenario, scoped(reached, id), own);
  }
  return output;
};
