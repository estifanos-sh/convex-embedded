import { embeddedIdentity } from "virtual:convex-embedded/identity";
import { BundleIdentity } from "./identity";
import { CoordinatorRuntime } from "./coordinator/runtime";

BundleIdentity.stamp(embeddedIdentity);
CoordinatorRuntime.open();
