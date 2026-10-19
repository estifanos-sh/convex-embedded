#pragma once

#include <ConvexEmbeddedSpecsJSI.h>

#include <memory>
#include <string>

#include "ConvexEmbeddedPlatform.h"

namespace facebook::react {

struct Pending;
struct Stores;

/// The pure C++ TurboModule (`specs/NativeConvexEmbedded.ts`) over the mobile library's C ABI. The
/// core and QuickJS run on the library's serial thread; each method here posts to it or to the
/// platform and settles its promise through the JavaScript call invoker.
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

  std::string bridgeContractId(jsi::Runtime &rt);
  std::string wireContractId(jsi::Runtime &rt);
  std::string storageBindingContractId(jsi::Runtime &rt);
  jsi::Value open(jsi::Runtime &rt, std::string path, std::string selectorKey,
                  std::string defaultIdentityKey);
  jsi::Value remove(jsi::Runtime &rt, std::string path);
  jsi::Value call(jsi::Runtime &rt, double handle, jsi::Object request);
  jsi::Object docs(jsi::Runtime &rt, std::string names, jsi::Object rows, jsi::Object commitTs);
  std::string place(jsi::Runtime &rt, std::string dir, jsi::Object files, std::string icu);
  void random(jsi::Runtime &rt, jsi::Object view);
  jsi::Value socketOpen(jsi::Runtime &rt, double handle, double id, std::string url,
                        jsi::Object headers);
  jsi::Value socketGone(jsi::Runtime &rt, double handle, double id);
  void socketSend(jsi::Runtime &rt, double handle, double id, std::string message);
  void socketClose(jsi::Runtime &rt, double handle, double id, double code, std::string reason);
  jsi::Value exportFile(jsi::Runtime &rt, double handle, std::string key, double op, double size,
                        std::optional<std::string> contentType);
  void releaseFile(jsi::Runtime &rt, double handle, std::string url);
  jsi::Value importBlob(jsi::Runtime &rt, double handle, std::string blobId, double offset,
                        double size, double op, double chunk);
  jsi::Value exportBlob(jsi::Runtime &rt, double handle, std::string key, double op, double size);
  jsi::Value upload(jsi::Runtime &rt, double handle, std::string uploadUrl,
                    std::optional<std::string> contentType, double op, double size);
  jsi::Value download(jsi::Runtime &rt, double handle, std::string url, double op, double chunk);
  void abortDownloads(jsi::Runtime &rt, double handle);
  jsi::Value close(jsi::Runtime &rt, double handle);
  jsi::Object memory(jsi::Runtime &rt);
  void hold(jsi::Runtime &rt);
  void resume(jsi::Runtime &rt);

 private:
  std::shared_ptr<convex_embedded::Platform> platform_;
  std::shared_ptr<Pending> pending_;
  std::shared_ptr<Stores> stores_;
};

}  // namespace facebook::react
