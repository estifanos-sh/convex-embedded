#pragma once

#include <ConvexEmbeddedSpecsJSI.h>

#include <memory>
#include <optional>
#include <string>

#include "ConvexEmbeddedPlatform.h"

namespace facebook::react {

struct Unsettled;
struct Stores;
struct Listeners;

/// docs/spec/runtime/native.yaml, Module, Platform
class NativeConvexEmbedded : public NativeConvexEmbeddedCxxSpec<NativeConvexEmbedded> {
 public:
  NativeConvexEmbedded(std::shared_ptr<CallInvoker> jsInvoker,
                       std::shared_ptr<convex_embedded::Platform> platform);
#ifdef __ANDROID__
  /// docs/spec/runtime/native.yaml, Module
  explicit NativeConvexEmbedded(std::shared_ptr<CallInvoker> jsInvoker);
#endif
  /// docs/spec/runtime/native.yaml, Leaked
  ~NativeConvexEmbedded() override;

  void admit(jsi::Runtime &rt, std::string bridge, std::string wire, std::string storage);
  jsi::Value open(jsi::Runtime &rt, std::string path, std::string selectorKey,
                  std::string defaultIdentityKey, jsi::Object performer,
                  std::optional<std::string> keychainAccessGroup);
  jsi::Value remove(jsi::Runtime &rt, std::string path,
                    std::optional<std::string> keychainAccessGroup);
  jsi::Value call(jsi::Runtime &rt, double handle, jsi::Object request);
  void give(jsi::Runtime &rt, double handle, jsi::Object inputs);
  jsi::Object value(jsi::Runtime &rt, jsi::Object encoded, jsi::Object commitTs,
                    std::string marker);
  jsi::Value place(jsi::Runtime &rt, std::string dir, std::string manifest, std::string icu);
  jsi::String resolve(jsi::Runtime &rt, std::string path);
  void random(jsi::Runtime &rt, jsi::Object view);
  jsi::Value exportFile(jsi::Runtime &rt, double handle, std::string key, double op, double size,
                        std::optional<std::string> contentType);
  void releaseFile(jsi::Runtime &rt, double handle, std::string url);
  jsi::Value importBlob(jsi::Runtime &rt, double handle, std::string blobId, double offset,
                        double size, double op, double chunk);
  jsi::Value exportBlob(jsi::Runtime &rt, double handle, std::string key, double op, double size);
  jsi::Value close(jsi::Runtime &rt, double handle);
#ifdef CONVEX_EMBEDDED_DIAGNOSTICS
  jsi::Object memory(jsi::Runtime &rt);
  void hold(jsi::Runtime &rt);
  void resume(jsi::Runtime &rt);
#endif

 private:
  std::string named(const std::string &resolved);

  std::shared_ptr<convex_embedded::Platform> platform_;
  std::shared_ptr<Unsettled> pending_;
  std::shared_ptr<Stores> stores_;
  std::shared_ptr<Listeners> listeners_;
};

}  // namespace facebook::react
