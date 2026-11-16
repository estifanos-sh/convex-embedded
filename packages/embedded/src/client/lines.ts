import type { Logged } from "../storage/call";
import type { ConvexLogger } from "./logger";
import type { Logs } from "../../../../docs/spec/sync/hosted.yaml";

const INFO_COLOR = "color:rgb(0, 145, 255)";
const PREFIX = { query: "Q", mutation: "M", action: "A" } as const;

/** {@link Logs} */
export class Lines {
  constructor(private readonly logger: ConvexLogger) {}

  print({ function: kind, path, lines }: Logged): void {
    const prefix = `[CONVEX ${PREFIX[kind]}(${path})]`;
    for (const line of lines) {
      const match = line.match(/^\[.*?\] /);
      if (match === null) {
        this.logger.error(`${prefix} Could not parse console.log`);
        continue;
      }
      this.logger.log(
        `%c${prefix} [${line.slice(1, match[0].length - 2)}]`,
        INFO_COLOR,
        line.slice(match[0].length),
      );
    }
  }
}
