import { parentPort, workerData } from "node:worker_threads";

import { EmbeddedInvariantError } from "../lib/error";
import { decodeThreadData, NativeHost } from "./host";
import { Thread } from "./thread";

const data = decodeThreadData(workerData);
if (parentPort === null || data === undefined)
  throw new EmbeddedInvariantError("The Node store worker was started without its client.");
new Thread(parentPort, new NativeHost(NativeHost.artifact(), data));
