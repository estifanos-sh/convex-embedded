import { embeddedIdentity } from "virtual:convex-embedded/identity";
import { BundleIdentity } from "../worker/identity";
import { EmbeddedDefinitionError } from "../lib/error";
import type { InitRequest, ProgramImage, WorkerResponse } from "../worker/protocol";
import type { Worker } from "../worker/runtime";
import { Coordinator } from "./coordinator/runtime";
import { Opfs } from "./opfs";
import { Program } from "./program";

const bundle = BundleIdentity.decode(embeddedIdentity);
if (bundle === undefined) {
  throw new EmbeddedDefinitionError("ConvexEmbeddedClient received a malformed bundle identity.");
}
Coordinator.open(bundle, open, (path) => new Opfs().delete(path));

/**
 * The storage runtime over the bundled application. Everything it needs starts at once: the
 * runtime and application chunks, the module (the page's, or one compiled here), and the store's
 * files.
 */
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
  // Convex refuses to run functions on a page unless this flag is set on its window.
  Reflect.set(globalThis, "__convexAllowFunctionsInBrowser", true);
  const embedded = import("virtual:convex-embedded");
  embedded.catch(() => undefined);
  const { BrowserWorker } = await import("./runtime");
  return BrowserWorker.init(request, post, { embedded, program, cell: { opfs, acquired } });
}
