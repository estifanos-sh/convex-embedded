/**
 * The code of a refusal Convex's HTTP API answered with a non-success status, whose body
 * `ConvexHttpClient` throws as the error's message: `{"code": ..., "message": ...}`.
 */
export class Code {
  static decode(this: void, error: unknown): string | undefined {
    if (!(error instanceof Error)) return undefined;
    try {
      const body: unknown = JSON.parse(error.message);
      return typeof body === "object" &&
        body !== null &&
        "code" in body &&
        typeof body.code === "string"
        ? body.code
        : undefined;
    } catch {
      return undefined;
    }
  }
}
