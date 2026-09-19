import { embeddedIdentity } from "virtual:convex-embedded/identity";
import { setEmbeddedIdentity } from "./identity";
import { createConvexEmbeddedCoordinatedWorkerFromMessage } from "./coordinator/runtime";

setEmbeddedIdentity(embeddedIdentity);
createConvexEmbeddedCoordinatedWorkerFromMessage();
