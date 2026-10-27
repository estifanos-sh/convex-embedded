import { EmbeddedInvalidArgumentError } from "./error";

/**
 * A deployment URL as Convex's clients accept one (`validateDeploymentUrl` in convex 1.48), refused
 * in Convex's words unless the application passed `skipConvexDeploymentUrlCheck`.
 */
export class DeploymentUrl {
  static decode(this: void, input: unknown): string {
    if (input === undefined)
      throw new EmbeddedInvalidArgumentError(
        "Client created with undefined deployment address. If you used an environment variable, check that it's set.",
        true,
      );
    if (typeof input !== "string")
      throw new EmbeddedInvalidArgumentError(
        `Invalid deployment address: found ${input === null ? "null" : String(Object(input))}".`,
        true,
      );
    if (!(input.startsWith("http:") || input.startsWith("https:")))
      throw new EmbeddedInvalidArgumentError(
        `Invalid deployment address: Must start with "https://" or "http://". Found "${input}".`,
        true,
      );
    try {
      new URL(input);
    } catch {
      throw new EmbeddedInvalidArgumentError(
        `Invalid deployment address: "${input}" is not a valid URL. If you believe this URL is correct, use the \`skipConvexDeploymentUrlCheck\` option to bypass this.`,
        true,
      );
    }
    if (input.endsWith(".convex.site"))
      throw new EmbeddedInvalidArgumentError(
        `Invalid deployment address: "${input}" ends with .convex.site, which is used for HTTP Actions. Convex deployment URLs typically end with .convex.cloud? If you believe this URL is correct, use the \`skipConvexDeploymentUrlCheck\` option to bypass this.`,
        true,
      );
    return input;
  }
}
