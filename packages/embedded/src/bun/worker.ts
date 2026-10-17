import { parentPort, workerData } from "node:worker_threads";

import { native } from "@estifanos-sh/convex-embedded/bun/native";

import { EmbeddedInvariantError } from "../lib/error";
import { record, text } from "../lib/record";
import { NativeHost } from "../node/host";
import { Thread } from "../node/thread";
import { Artifact } from "../storage/artifact";

const data = record(workerData);
const application = text(data?.application);
const path = text(data?.path);
if (parentPort === null || application === undefined || path === undefined)
  throw new EmbeddedInvariantError("The Bun store worker was started without its client.");
new Thread(
  parentPort,
  new NativeHost(Artifact.decode(native, "@estifanos-sh/convex-embedded/bun/native"), {
    application,
    path,
  }),
);
