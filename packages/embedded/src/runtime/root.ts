import { globals } from "./installed";
import { Script } from "./script";

// The pack's composition root, evaluated before any application module: Convex's globals must
// exist when an application module's top level runs, and only module order runs code that early.
export const device = new Script(globals);
