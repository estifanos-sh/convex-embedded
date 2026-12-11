import { unbase64url } from "../lib/base64";
import type { Signed } from "../../../../docs/spec/runtime/client.yaml";

/** {@link Signed} */
export class Claims {
  static decode(this: void, token: string): Record<string, unknown> | undefined {
    const body = token.split(".")[1];
    if (body === undefined) return undefined;
    try {
      const claims: unknown = JSON.parse(unbase64url(body));
      return typeof claims === "object" && claims !== null && !Array.isArray(claims)
        ? Object.fromEntries(Object.entries(claims))
        : undefined;
    } catch {
      return undefined;
    }
  }
}
