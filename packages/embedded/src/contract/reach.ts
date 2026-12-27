import type { Deployment } from "../../../../docs/spec/mutations/replay.yaml";

/** {@link Deployment} */
export const REACH = {
  replicated: ["Replicated functions cannot access ", "."],
  local: ["Local functions cannot access ", "."],
  table: ["non-replicated table ", ""],
  revisions: ["revisions for non-replicated table ", ""],
  called: ["Embedded replicated functions cannot call ", "."],
  absent: ["Could not find public function for '", "'."],
  required: ["A row holds every required collaborative field, and ", " is missing."],
  nulled: ["A collaborative field holds no null, and ", " is null."],
  open: ["ctx.open takes an array of values and a function over them", "."],
  chained: ["A query can only be chained once and can't be chained after iteration begins", "."],
} as const;

/** {@link Deployment} */
export function reach(text: keyof typeof REACH, named: string): string {
  return REACH[text].join(named);
}
