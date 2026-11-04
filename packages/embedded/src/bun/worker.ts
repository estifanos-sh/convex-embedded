import { parentPort, workerData } from "node:worker_threads";

import { native } from "@estifanos-sh/convex-embedded/bun/native";

import { EmbeddedInvariantError } from "../lib/error";
import { decodeThreadData, NativeHost } from "../node/host";
import { Thread } from "../node/thread";
import { Artifact } from "../storage/artifact";

const data = decodeThreadData(workerData);
if (parentPort === null || data === undefined)
  throw new EmbeddedInvariantError("The Bun store worker was started without its client.");
new Thread(
  parentPort,
  new NativeHost(Artifact.decode(native, "@estifanos-sh/convex-embedded/bun/native"), data),
);
