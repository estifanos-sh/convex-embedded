import { unbase64url } from "../lib/base64";

/** The claims a JWT carries, which its holder reads without verifying them. */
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
