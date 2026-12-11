import { globals } from "./installed";
import { Script } from "./script";

// docs/spec/runtime/shim.yaml, Installed
export const device = new Script(globals);
