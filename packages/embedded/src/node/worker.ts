import { parentPort, workerData } from "node:worker_threads";

import { EmbeddedInvariantError } from "../lib/error";
import { record, text } from "../lib/record";
import { NativeHost } from "./host";
import { Thread } from "./thread";

const data = record(workerData);
const application = text(data?.application);
const path = text(data?.path);
if (parentPort === null || application === undefined || path === undefined)
  throw new EmbeddedInvariantError("The Node store worker was started without its client.");
new Thread(parentPort, new NativeHost(NativeHost.artifact(), { application, path }));
