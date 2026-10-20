package dev.convex.embedded.rn

import com.facebook.react.ReactPackage
import com.facebook.react.bridge.NativeModule
import com.facebook.react.bridge.ReactApplicationContext
import com.facebook.react.uimanager.ViewManager
import dev.convex.embedded.mobile.Native

/**
 * Where React Native hands a library its `ReactApplicationContext`. The module itself is pure C++
 * (`cpp/NativeConvexEmbedded.cpp`), which has no way to reach the context its blob module, files
 * directories and OkHttp client need, so this package gives the platform its context and the C++
 * module its platform, and registers no module of its own.
 */
class ConvexEmbeddedPackage : ReactPackage {
  override fun createNativeModules(reactContext: ReactApplicationContext): List<NativeModule> {
    Native.attach(ConvexEmbeddedPlatform(reactContext), reactContext.assets)
    return emptyList()
  }

  override fun createViewManagers(reactContext: ReactApplicationContext): List<ViewManager<*, *>> =
    emptyList()
}
