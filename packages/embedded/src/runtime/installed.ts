import { Engine } from "./engine";
import { Globals } from "./globals/globals";

// docs/spec/runtime/shim.yaml, Installed
const engine = new Engine();
export const globals = new Globals(engine, engine.port);
globals.install();
