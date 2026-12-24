/**
 * Whom a staged call's stamp names (docs/spec/storage/stage.yaml, Stamped): the subject a token's
 * UTF-8 claims name, as Convex and the core read them, so one subject's two JSON spellings name one
 * account and two subjects never one.
 */
import { Stage } from "../../src/browser/stage";

/** A token whose claims are `json`, UTF-8 encoded as a JWT's are. */
const token = (json: string): string => `h.${Buffer.from(json).toString("base64url")}.s`;

export class Bearer {
  /** Each pair of subjects a stamp tells apart otherwise than Convex does, both `listed` in
   * `reds/` or neither. */
  run(listed: boolean): string[] {
    const literal = Stage.bearer(token('{"iss":"i","sub":"é"}'));
    const escaped = Stage.bearer(token('{"iss":"i","sub":"\\u00e9"}'));
    const other = Stage.bearer(token('{"iss":"i","sub":"\\u00c3\\u00a9"}'));
    const failures: string[] = [];
    if (literal === undefined || escaped === undefined || other === undefined)
      return ["a stamp reads no issuer and subject from a JWT naming both"];
    if (!Stage.same(literal, escaped))
      failures.push("a stamp tells é apart from its JSON escape \\u00e9, one subject");
    if (Stage.same(literal, other))
      failures.push("a stamp reads é as Ã©, another subject, and names both one account");
    if (!listed) return failures;
    if (failures.length === 2) return [];
    return [
      ...failures,
      "a listed pair reads as Convex reads it: delete its row from bench/oracle/reds/",
    ];
  }
}
