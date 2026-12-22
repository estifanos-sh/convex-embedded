import type { Deployment } from "../../../../docs/spec/mutations/replay.yaml";

/** {@link Deployment} */
export const REACH = {
  replicated: ["Replicated functions cannot access ", "."],
  local: ["Local functions cannot access ", "."],
  table: ["non-replicated table ", ""],
  revisions: ["revisions for non-replicated table ", ""],
} as const;

/** {@link Deployment} */
export function reach(text: keyof typeof REACH, named: string): string {
  return REACH[text].join(named);
}
