import { globals } from "./installed";
import { Script } from "./script";

// docs/spec/runtime/shim.yaml, Installed; docs/engineering/shape.yaml, Shim
export const device = new Script(globals);
