package sh.estifanos.convex.embedded.rn

import com.facebook.react.ReactPackage
import com.facebook.react.bridge.NativeModule
import com.facebook.react.bridge.ReactApplicationContext
import com.facebook.react.uimanager.ViewManager

/// docs/spec/runtime/native.yaml, Packaged, Module
class ConvexEmbeddedPackage : ReactPackage {
  override fun createNativeModules(reactContext: ReactApplicationContext): List<NativeModule> {
    Native.attach(ConvexEmbeddedPlatform(reactContext), reactContext.assets)
    return emptyList()
  }

  override fun createViewManagers(reactContext: ReactApplicationContext): List<ViewManager<*, *>> =
    emptyList()
}
