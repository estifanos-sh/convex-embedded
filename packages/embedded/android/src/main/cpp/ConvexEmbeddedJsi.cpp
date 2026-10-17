#include <jni.h>
#include <jsi/jsi.h>

#include "ConvexEmbeddedCalls.h"
#include "ConvexEmbeddedRows.h"

using namespace facebook;

/// Installs the module's host functions (`docs`, `call`, `callSync`) in the runtime `runtime`
/// points to, on an object set as `globalThis` property `name`, for the module to hand on: Expo's
/// Kotlin API hands C++ no JSI object.
extern "C" JNIEXPORT void JNICALL Java_dev_convex_embedded_mobile_Jsi_install(
    JNIEnv *env, jclass, jlong runtime, jstring name) {
  jsi::Runtime &rt = *reinterpret_cast<jsi::Runtime *>(runtime);
  jsi::Object target(rt);
  jsi::Value value(rt, target);
  ConvexEmbeddedRowsInstall(&rt, &value);
  ConvexEmbeddedCallsInstall(&rt, &value);
  const char *chars = env->GetStringUTFChars(name, nullptr);
  rt.global().setProperty(rt, chars, std::move(target));
  env->ReleaseStringUTFChars(name, chars);
}
