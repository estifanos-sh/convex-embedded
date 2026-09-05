import { requireOptionalNativeModule } from "expo";

import { createNativeModuleLoader, type NativeModule } from "./module";

export const loadNativeModule = createNativeModuleLoader(() =>
  requireOptionalNativeModule<NativeModule>("ConvexEmbeddedNative"),
);
