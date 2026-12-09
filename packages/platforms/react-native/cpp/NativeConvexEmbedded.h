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

/// The pure C++ TurboModule (`specs/NativeConvexEmbedded.ts`) over the host library's C ABI. The
/// core and QuickJS run on the library's serial thread; each method here posts to it or to the
/// platform and settles its promise through the JavaScript call invoker. Each store's performer
/// hands its IO to the platform on that thread and its application's effects to JavaScript.
class NativeConvexEmbedded : public NativeConvexEmbeddedCxxSpec<NativeConvexEmbedded> {
 public:
  NativeConvexEmbedded(std::shared_ptr<CallInvoker> jsInvoker,
                       std::shared_ptr<convex_embedded::Platform> platform);
#ifdef __ANDROID__
  /// The constructor autolinking's generated provider calls; Android's platform is the one the
  /// application's `ConvexEmbeddedPackage` attached.
  explicit NativeConvexEmbedded(std::shared_ptr<CallInvoker> jsInvoker);
#endif
  /// Closes the stores JavaScript left open and releases the pending promises' functions.
  ~NativeConvexEmbedded() override;

  void admit(jsi::Runtime &rt, std::string bridge, std::string wire, std::string storage);
  jsi::Value open(jsi::Runtime &rt, std::string path, std::string selectorKey,
                  std::string defaultIdentityKey, jsi::Object performer,
                  std::optional<std::string> keychainAccessGroup);
  jsi::Value remove(jsi::Runtime &rt, std::string path,
                    std::optional<std::string> keychainAccessGroup);
  jsi::Value call(jsi::Runtime &rt, double handle, jsi::Object request);
  void give(jsi::Runtime &rt, double handle, jsi::Object inputs);
  jsi::Object docs(jsi::Runtime &rt, std::string names, jsi::Object rows, jsi::Object commitTs);
  jsi::Object value(jsi::Runtime &rt, jsi::Object encoded, jsi::Object commitTs,
                    std::string marker);
  jsi::Value place(jsi::Runtime &rt, std::string dir, std::string manifest, std::string icu);
  jsi::String resolve(jsi::Runtime &rt, std::string path);
  void random(jsi::Runtime &rt, jsi::Object view);
  jsi::Value exportFile(jsi::Runtime &rt, double handle, std::string key, double op, double size,
                        std::optional<std::string> contentType);
  void releaseFile(jsi::Runtime &rt, double handle, std::string url);
  void advertise(jsi::Runtime &rt, double handle, jsi::Object key, double port);
  void browse(jsi::Runtime &rt, double handle, jsi::Object add, jsi::Object drop);
  void unadvertise(jsi::Runtime &rt, double handle);
  jsi::Value importBlob(jsi::Runtime &rt, double handle, std::string blobId, double offset,
                        double size, double op, double chunk);
  jsi::Value exportBlob(jsi::Runtime &rt, double handle, std::string key, double op, double size);
  jsi::Value close(jsi::Runtime &rt, double handle);
  jsi::Object memory(jsi::Runtime &rt);
  void hold(jsi::Runtime &rt);
  void resume(jsi::Runtime &rt);

 private:
  std::shared_ptr<convex_embedded::Platform> platform_;
  std::shared_ptr<Unsettled> pending_;
  std::shared_ptr<Stores> stores_;
  std::shared_ptr<Listeners> listeners_;
};

}  // namespace facebook::react
