import { Port } from "./context/port";
import { Engine } from "./engine";
import { Globals } from "./globals/globals";

// `./root` imports this module first, so it evaluates before every other module the shim reaches:
// any of them may construct a global Convex defines (`TextEncoder`, `URL`) at its top level.
const engine = new Engine();
export const globals = new Globals(engine, new Port(engine.port));
globals.install();
