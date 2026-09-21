import { embeddedIdentity } from "virtual:convex-embedded/identity";
import { setEmbeddedIdentity } from "./identity";
import { CoordinatorRuntime } from "./coordinator/runtime";

setEmbeddedIdentity(embeddedIdentity);
CoordinatorRuntime.open();
