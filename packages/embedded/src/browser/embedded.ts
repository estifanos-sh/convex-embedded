import { embeddedIdentity } from "virtual:convex-embedded/identity";
import { BundleIdentity } from "../worker/identity";
import { EmbeddedDefinitionError } from "../lib/error";
import type { InitRequest, ProgramImage, WorkerResponse } from "../worker/protocol";
import type { Worker } from "../worker/runtime";
import { Coordinator } from "./coordinator/runtime";
import { Opfs } from "./opfs";
import { Program } from "./program";
import type { Reset } from "../../../../docs/spec/storage/opfs.md";
import type { Entered } from "../../../../docs/spec/runtime/browser.yaml";

const bundle = BundleIdentity.decode(embeddedIdentity);
if (bundle === undefined) {
  throw new EmbeddedDefinitionError("ConvexEmbeddedClient received a malformed bundle identity.");
}
Coordinator.open(bundle, open, erase);

/** {@link Entered} */
async function open(
  request: InitRequest,
  post: (response: WorkerResponse) => void,
  handed: Promise<ProgramImage | undefined>,
): Promise<Worker> {
  const program = Program.open(
    request.compiling === true ? handed.then((image) => image?.module) : undefined,
  );
  program.catch(() => undefined);
  const opfs = new Opfs();
  const acquired = opfs.database(request.storagePath);
  acquired.catch(() => undefined);
  // docs/spec/runtime/browser.yaml, Entered
  Reflect.set(globalThis, "__convexAllowFunctionsInBrowser", true);
  const embedded = import("virtual:convex-embedded");
  embedded.catch(() => undefined);
  const { BrowserWorker } = await import("./runtime");
  return new BrowserWorker({ embedded, program, cell: { opfs, acquired } }).open(request, post);
}

/** {@link Reset} */
async function erase(path: string): Promise<void> {
  const opfs = new Opfs();
  try {
    const [program] = await Promise.all([Program.open(), opfs.database(path)]);
    const { WasmArtifact } = await import("./artifact");
    const wasm = await WasmArtifact.open({ opfs, program });
    await wasm.artifact.module.Store.delete?.(path);
  } finally {
    opfs.close();
  }
  await opfs.unlist(path);
}
