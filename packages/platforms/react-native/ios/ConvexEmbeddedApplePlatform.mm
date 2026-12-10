#import <Foundation/Foundation.h>
#import <UIKit/UIKit.h>

#include <functional>
#include <memory>
#include <mutex>
#include <optional>
#include <set>
#include <stdexcept>
#include <string>

#include "ConvexEmbeddedPlatform.h"
#include "convex_embedded_host.h"

#if __has_include("ConvexEmbeddedNative/ConvexEmbeddedNative-Swift.h")
#import "ConvexEmbeddedNative/ConvexEmbeddedNative-Swift.h"
#else
#import "ConvexEmbeddedNative-Swift.h"
#endif

namespace convex_embedded {

namespace {

NSString *ns(const std::string &text) {
  return [[NSString alloc] initWithBytes:text.data()
                                  length:text.size()
                                encoding:NSUTF8StringEncoding] ?: @"";
}

std::string text(NSString *value) {
  const char *utf8 = value.UTF8String;
  return utf8 == nullptr ? std::string() : std::string(utf8);
}

void discarded(void *, CemBuffer buffer) noexcept { cem_buffer_free(buffer); }

/// Runs the body of a block Swift calls: an exception unwinding into Swift is undefined, so one
/// that escapes ends the process here.
template <typename Body>
void answering(Body body) noexcept {
  body();
}

/// A share of the background time the stores hold: the activity holding it ends once no share is
/// left, so a suspension or a close keeps it until the library answered.
class Latch {
 public:
  explicit Latch(dispatch_semaphore_t semaphore) : semaphore_(semaphore) {}
  Latch(const Latch &) = delete;
  Latch &operator=(const Latch &) = delete;
  ~Latch() { dispatch_semaphore_signal(semaphore_); }

  bool holds(dispatch_semaphore_t semaphore) const { return semaphore_ == semaphore; }

 private:
  dispatch_semaphore_t semaphore_;
};

/// docs/spec/storage/owner.yaml, Suspended: an expiring activity is held while an open store holds
/// its lease, and each store lets its lease go at the background edge or at the activity's expiry,
/// whichever comes first, its suspension fencing it; the next active notification takes every
/// lease again under a fresh activity. Suspensions and resumptions are given under the lock, so the
/// library's inbox takes them in the order the edges came.
struct Leases : std::enable_shared_from_this<Leases> {
  std::mutex mutex;
  std::set<uint64_t> open;
  std::set<uint64_t> suspended;
  std::shared_ptr<Latch> held;

  void opened(uint64_t handle) noexcept {
    std::lock_guard<std::mutex> guard(mutex);
    open.insert(handle);
    if (!held) hold();
  }

  void background() noexcept {
    std::lock_guard<std::mutex> guard(mutex);
    leave();
  }

  void foreground() noexcept {
    std::lock_guard<std::mutex> guard(mutex);
    for (uint64_t handle : suspended) cem_resume(handle, nullptr, discarded);
    suspended.clear();
    if (!open.empty()) hold();
  }

  /// What the close of `handle` keeps until the library closed the store; a store suspended in the
  /// background takes its lease again to close.
  std::shared_ptr<Latch> forget(uint64_t handle) noexcept {
    std::lock_guard<std::mutex> guard(mutex);
    open.erase(handle);
    suspended.erase(handle);
    if (!held) hold();
    std::shared_ptr<Latch> closing = held;
    if (open.empty()) held.reset();
    return closing;
  }

 private:
  struct Suspension {
    std::shared_ptr<Latch> held;
  };

  static void suspendedStore(void *context, CemBuffer error) noexcept {
    std::unique_ptr<Suspension> suspension(static_cast<Suspension *>(context));
    cem_buffer_free(error);
  }

  /// Under the lock: a fresh activity, the one before it ending with its last share. Its expiry
  /// lets the leases go and returns: the system has called the activity's time in by then, so
  /// waiting there would buy none.
  void hold() {
    dispatch_semaphore_t semaphore = dispatch_semaphore_create(0);
    held = std::make_shared<Latch>(semaphore);
    std::weak_ptr<Leases> leases = weak_from_this();
    [[NSProcessInfo processInfo]
        performExpiringActivityWithReason:@"Convex Embedded holds its stores"
                               usingBlock:^(BOOL expired) {
                                 if (!expired) {
                                   dispatch_semaphore_wait(semaphore, DISPATCH_TIME_FOREVER);
                                 } else if (std::shared_ptr<Leases> self = leases.lock()) {
                                   self->expire(semaphore);
                                 }
                               }];
  }

  void expire(dispatch_semaphore_t semaphore) noexcept {
    std::lock_guard<std::mutex> guard(mutex);
    if (held && held->holds(semaphore)) leave();
  }

  /// Under the lock: every store still holding its lease lets it go, each suspension keeping a
  /// share of the activity until the library answered it.
  void leave() {
    for (uint64_t handle : open) {
      if (!suspended.insert(handle).second) continue;
      cem_suspend(handle, std::make_unique<Suspension>(Suspension{held}).release(), suspendedStore);
    }
    held.reset();
  }
};

/// The platform of iOS, written in Swift (`ConvexEmbeddedApple.swift`) over the Swift library's
/// `Platform`, which this wraps for the C++ module.
class ApplePlatform final : public Platform {
 public:
  explicit ApplePlatform(NSObject *(^blobs)(void))
      : swift_([[ConvexEmbeddedApple alloc] initWithBlobs:blobs]) {
    std::shared_ptr<Leases> leases = leases_;
    background_ = [[NSNotificationCenter defaultCenter]
        addObserverForName:UIApplicationDidEnterBackgroundNotification
                    object:nil
                     queue:nil
                usingBlock:^(NSNotification *) { leases->background(); }];
    active_ = [[NSNotificationCenter defaultCenter]
        addObserverForName:UIApplicationDidBecomeActiveNotification
                    object:nil
                     queue:nil
                usingBlock:^(NSNotification *) { leases->foreground(); }];
  }

  ~ApplePlatform() override {
    [[NSNotificationCenter defaultCenter] removeObserver:background_];
    [[NSNotificationCenter defaultCenter] removeObserver:active_];
  }

  std::string resolve(const std::string &path) override {
    NSError *error = nil;
    NSString *resolved = [swift_ resolve:ns(path) error:&error];
    if (resolved == nil) throw std::runtime_error(text(error.localizedDescription));
    return text(resolved);
  }

  Origin origin() override {
    NSError *error = nil;
    NSString *located = [swift_ resourcesAndReturnError:&error];
    if (located == nil) throw std::runtime_error(text(error.localizedDescription));
    return Origin{text(located), nullptr};
  }

  void key(const std::string &store, const std::optional<std::string> &group,
           Answer<std::vector<uint8_t>> done) override {
    [swift_ key:ns(store)
          group:group ? ns(*group) : nil
           done:^(NSString *error, NSMutableData *key) {
             answering([&] {
               if (key == nil) return done(text(error), {});
               const auto *bytes = static_cast<const uint8_t *>(key.bytes);
               done(std::string(), std::vector<uint8_t>(bytes, bytes + key.length));
             });
           }];
  }

  void opened(uint64_t handle, const std::string &store,
              const std::optional<std::string> &group) override {
    NSError *error = nil;
    if (![swift_ opened:handle store:ns(store) group:group ? ns(*group) : nil error:&error]) {
      throw std::runtime_error(text(error.localizedDescription));
    }
    leases_->opened(handle);
  }

  void perform(uint64_t handle, const uint8_t *effects, size_t length) override {
    NSData *lent = [NSData dataWithBytesNoCopy:const_cast<uint8_t *>(effects)
                                        length:length
                                  freeWhenDone:NO];
    NSError *error = nil;
    if (![swift_ perform:handle effects:lent error:&error]) {
      throw std::runtime_error(text(error.localizedDescription));
    }
  }

  std::shared_ptr<void> closing(uint64_t handle) override {
    std::shared_ptr<Latch> held = leases_->forget(handle);
    [swift_ closing:handle];
    return held;
  }

  void exportFile(uint64_t handle, const std::string &key, uint32_t op, uint64_t size,
                  std::optional<std::string> contentType,
                  Answer<std::optional<std::string>> done) override {
    [swift_ exportFile:handle
                   key:ns(key)
                    op:op
                  size:size
           contentType:contentType ? ns(*contentType) : nil
                  done:^(NSString *error, NSString *url) {
                    answering([&] {
                      done(text(error), url == nil ? std::nullopt : std::optional(text(url)));
                    });
                  }];
  }

  void releaseFile(uint64_t handle, const std::string &url) override {
    [swift_ releaseFile:handle url:ns(url)];
  }

  void importBlob(uint64_t handle, const std::string &blobId, uint64_t offset, uint64_t size,
                  uint32_t op, uint32_t chunk, Done done) override {
    [swift_ importBlob:handle
                blobId:ns(blobId)
                offset:offset
                  size:size
                    op:op
                 chunk:chunk
                  done:^(NSString *error) {
                    answering([&] { done(text(error)); });
                  }];
  }

  void exportBlob(uint64_t handle, const std::string &key, uint32_t op, uint64_t size,
                  Answer<Blob> done) override {
    [swift_ exportBlob:handle
                   key:ns(key)
                    op:op
                  size:size
                  done:^(NSString *error, NSString *blobId, double length) {
                    answering([&] {
                      Blob blob;
                      if (blobId != nil) {
                        blob.present = true;
                        blob.id = text(blobId);
                        blob.size = length;
                      }
                      done(text(error), blob);
                    });
                  }];
  }

  void slotClear(const std::string &store, const std::string &name,
                 const std::optional<std::string> &group, Done done) override {
    [swift_ slotClear:ns(store)
                 name:ns(name)
                group:group ? ns(*group) : nil
                 done:^(NSString *error) {
                   answering([&] { done(text(error)); });
                 }];
  }

#ifdef CONVEX_EMBEDDED_DIAGNOSTICS
  Memory memory() override {
    NSArray<NSNumber *> *read = [swift_ memory];
    if (read.count != 2) throw std::runtime_error("task_info(TASK_VM_INFO) failed");
    return Memory{"phys_footprint", read[0].doubleValue, read[1].doubleValue};
  }
#endif

 private:
  ConvexEmbeddedApple *swift_;
  std::shared_ptr<Leases> leases_ = std::make_shared<Leases>();
  id background_;
  id active_;
};

}  // namespace

std::shared_ptr<Platform> applePlatform(NSObject *(^blobs)(void)) {
  return std::make_shared<ApplePlatform>(blobs);
}

}  // namespace convex_embedded
