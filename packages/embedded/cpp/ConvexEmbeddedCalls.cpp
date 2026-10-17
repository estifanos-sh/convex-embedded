#include "ConvexEmbeddedCalls.h"

#include <ReactCommon/CallInvoker.h>
#include <jsi/jsi.h>
#include <react/renderer/runtimescheduler/RuntimeSchedulerBinding.h>
#include <react/renderer/runtimescheduler/RuntimeSchedulerCallInvoker.h>

#include <memory>
#include <optional>

#include "ConvexEmbeddedViewed.hpp"
#include "convex_embedded_mobile.h"

using namespace facebook;

namespace {

/// A reply the library answered, the bytes of the `ArrayBuffer` JavaScript reads it from, freed
/// by the library once the runtime collects that buffer.
class Reply final : public jsi::MutableBuffer {
 public:
  explicit Reply(CemBuffer buffer) : buffer_(buffer) {}
  ~Reply() override { cem_buffer_free(buffer_); }
  Reply(const Reply &) = delete;
  Reply &operator=(const Reply &) = delete;
  size_t size() const override { return buffer_.len; }
  uint8_t *data() override { return buffer_.ptr; }

 private:
  CemBuffer buffer_;
};

/// One posted call's promise: the library settles it from whichever thread answers, and the
/// runtime's scheduler resolves it on the JavaScript thread, which alone touches `resolve` and
/// frees this.
struct Pending {
  std::shared_ptr<react::CallInvoker> invoker;
  std::optional<jsi::Function> resolve;
};

void settle(void *context, CemBuffer buffer) {
  auto *pending = static_cast<Pending *>(context);
  auto reply = std::make_shared<Reply>(buffer);
  std::shared_ptr<react::CallInvoker> invoker = pending->invoker;
  // A runtime gone before this runs drops the task: the reply is freed with it, and `pending`,
  // whose function only that runtime's thread may release, is left.
  invoker->invokeAsync(react::SchedulerPriority::ImmediatePriority,
                       [pending, reply](jsi::Runtime &runtime) {
                         std::unique_ptr<Pending> owned(pending);
                         owned->resolve->call(runtime, jsi::ArrayBuffer(runtime, reply));
                       });
}

/// A new promise, its resolver kept in `pending`.
jsi::Value promise(jsi::Runtime &runtime, Pending &pending) {
  jsi::Function executor = jsi::Function::createFromHostFunction(
      runtime, jsi::PropNameID::forAscii(runtime, "settle"), 2,
      [&pending](jsi::Runtime &runtime, const jsi::Value &, const jsi::Value *args,
                 size_t) -> jsi::Value {
        pending.resolve.emplace(args[0].asObject(runtime).asFunction(runtime));
        return jsi::Value::undefined();
      });
  return runtime.global()
      .getPropertyAsFunction(runtime, "Promise")
      .callAsConstructor(runtime, executor);
}

}  // namespace

void ConvexEmbeddedCallsInstall(void *runtimePointer, const void *targetPointer) {
  jsi::Runtime &runtime = *static_cast<jsi::Runtime *>(runtimePointer);
  jsi::Object target = static_cast<const jsi::Value *>(targetPointer)->asObject(runtime);
  target.setProperty(
      runtime, "callSync",
      jsi::Function::createFromHostFunction(
          runtime, jsi::PropNameID::forAscii(runtime, "callSync"), 2,
          [](jsi::Runtime &runtime, const jsi::Value &, const jsi::Value *args,
             size_t) -> jsi::Value {
            auto handle = static_cast<uint64_t>(args[0].asNumber());
            auto [bytes, length] = convex_embedded::viewed(runtime, args[1]);
            return jsi::ArrayBuffer(runtime,
                                    std::make_shared<Reply>(cem_request(handle, bytes, length)));
          }));
  auto binding = react::RuntimeSchedulerBinding::getBinding(runtime);
  if (!binding) throw jsi::JSError(runtime, "the runtime has no scheduler to settle calls through");
  auto invoker = std::make_shared<react::RuntimeSchedulerCallInvoker>(
      binding->getRuntimeScheduler());
  // A call the library does not take, a remote call, which blocks, answers `undefined` for the
  // module's queue to run.
  target.setProperty(
      runtime, "call",
      jsi::Function::createFromHostFunction(
          runtime, jsi::PropNameID::forAscii(runtime, "call"), 2,
          [invoker](jsi::Runtime &runtime, const jsi::Value &, const jsi::Value *args,
                    size_t) -> jsi::Value {
            auto handle = static_cast<uint64_t>(args[0].asNumber());
            auto [bytes, length] = convex_embedded::viewed(runtime, args[1]);
            auto pending = std::make_unique<Pending>(Pending{invoker, std::nullopt});
            jsi::Value value = promise(runtime, *pending);
            if (!cem_call(handle, bytes, length, pending.get(), settle)) {
              return jsi::Value::undefined();
            }
            pending.release();
            return value;
          }));
}
