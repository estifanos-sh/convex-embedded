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

/// docs/spec/storage/durability.md, Edges, and docs/spec/storage/owner.yaml, Suspended: a store
/// whose fence of the cycle settled lets its lease go before the background time ends, and takes it
/// again at the next active notification. The lock is recursive: the system may call the
/// expiration handler inside `begin`, and a closed store's `cem_suspend` settles inside the call. A
/// cycle runs from a background notification to the next active one: AppState emits no second
/// `background` between them, so none would report its fence.
struct Leases : std::enable_shared_from_this<Leases> {
  std::recursive_mutex mutex;
  std::set<uint64_t> open;
  std::set<uint64_t> waiting;
  std::set<uint64_t> suspended;
  uint64_t cycle = 0;
  bool background = false;
  UIBackgroundTaskIdentifier task = UIBackgroundTaskInvalid;

  void begin() {
    std::lock_guard<std::recursive_mutex> guard(mutex);
    if (background) return;
    background = true;
    ++cycle;
    waiting = open;
    if (waiting.empty()) {
      end(task);
      return;
    }
    if (task != UIBackgroundTaskInvalid) return;
    std::shared_ptr<Leases> self = shared_from_this();
    __block UIBackgroundTaskIdentifier id = UIBackgroundTaskInvalid;
    id = [[UIApplication sharedApplication] beginBackgroundTaskWithExpirationHandler:^{
      self->end(id);
    }];
    task = id;
  }

  void foreground() {
    std::lock_guard<std::recursive_mutex> guard(mutex);
    background = false;
    for (uint64_t handle : suspended) cem_resume(handle, nullptr, discarded);
    suspended.clear();
  }

  void settle(uint64_t handle, uint64_t reported) {
    std::lock_guard<std::recursive_mutex> guard(mutex);
    if (reported != cycle) return;
    if (!background || open.count(handle) == 0) return release(handle);
    suspended.insert(handle);
    cem_suspend(handle, std::make_unique<Suspension>(Suspension{shared_from_this(), handle}).release(),
                suspendedStore);
  }

  void forget(uint64_t handle) {
    std::lock_guard<std::recursive_mutex> guard(mutex);
    open.erase(handle);
    suspended.erase(handle);
    release(handle);
  }

  struct Suspension {
    std::shared_ptr<Leases> leases;
    uint64_t handle;
  };

  static void suspendedStore(void *context, CemBuffer error) noexcept {
    std::unique_ptr<Suspension> suspension(static_cast<Suspension *>(context));
    cem_buffer_free(error);
    std::lock_guard<std::recursive_mutex> guard(suspension->leases->mutex);
    suspension->leases->release(suspension->handle);
  }

  void release(uint64_t handle) {
    if (waiting.erase(handle) > 0 && waiting.empty()) end(task);
  }

  void end(UIBackgroundTaskIdentifier id) {
    std::lock_guard<std::recursive_mutex> guard(mutex);
    if (id == UIBackgroundTaskInvalid || id != task) return;
    task = UIBackgroundTaskInvalid;
    waiting.clear();
    [[UIApplication sharedApplication] endBackgroundTask:id];
  }
};

/// The platform of iOS: URLSession's sockets and transfers, written in Swift
/// (`ConvexEmbeddedApple.swift`), which this wraps for the C++ module.
class ApplePlatform final : public Platform {
 public:
  explicit ApplePlatform(NSObject *(^blobs)(void))
      : swift_([[ConvexEmbeddedApple alloc] initWithBlobs:blobs]) {
    std::shared_ptr<Leases> leases = leases_;
    background_ = [[NSNotificationCenter defaultCenter]
        addObserverForName:UIApplicationDidEnterBackgroundNotification
                    object:nil
                     queue:nil
                usingBlock:^(NSNotification *) { leases->begin(); }];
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

  void opened(uint64_t handle) override {
    NSError *error = nil;
    if (![swift_ opened:handle error:&error]) {
      throw std::runtime_error(text(error.localizedDescription));
    }
    std::lock_guard<std::recursive_mutex> guard(leases_->mutex);
    leases_->open.insert(handle);
  }

  void closing(uint64_t handle) override {
    leases_->forget(handle);
    [swift_ closing:handle];
  }

  uint64_t cycle() override {
    std::lock_guard<std::recursive_mutex> guard(leases_->mutex);
    return leases_->cycle;
  }

  void fenced(uint64_t handle, uint64_t cycle) override { leases_->settle(handle, cycle); }

  void socketOpen(uint64_t handle, uint32_t id, const std::string &url, const Headers &headers,
                  Done opened) override {
    NSMutableDictionary<NSString *, NSString *> *fields = [NSMutableDictionary dictionary];
    for (const auto &[name, value] : headers) fields[ns(name)] = ns(value);
    [swift_ socketOpen:handle
                    id:id
                   url:ns(url)
               headers:fields
                opened:^(NSString *error) { opened(text(error)); }];
  }

  void socketGone(uint64_t handle, uint32_t id, Gone gone) override {
    [swift_ socketGone:handle
                    id:id
                  gone:^(NSNumber *code, NSString *reason) {
                    gone(code == nil ? std::nullopt
                                     : std::optional<uint32_t>(code.unsignedIntValue),
                         text(reason));
                  }];
  }

  void socketSend(uint64_t handle, uint32_t id, const std::string &message) override {
    [swift_ socketSend:handle id:id message:ns(message)];
  }

  void socketClose(uint64_t handle, uint32_t id, int code, const std::string &reason) override {
    [swift_ socketClose:handle id:id code:code reason:ns(reason)];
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
                    done(text(error), url == nil ? std::nullopt : std::optional(text(url)));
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
                  done:^(NSString *error) { done(text(error)); }];
  }

  void exportBlob(uint64_t handle, const std::string &key, uint32_t op, uint64_t size,
                  Answer<Blob> done) override {
    [swift_ exportBlob:handle
                   key:ns(key)
                    op:op
                  size:size
                  done:^(NSString *error, NSString *blobId, double length) {
                    Blob blob;
                    if (blobId != nil) {
                      blob.present = true;
                      blob.id = text(blobId);
                      blob.size = length;
                    }
                    done(text(error), blob);
                  }];
  }

  void upload(uint64_t handle, const std::string &url, std::optional<std::string> contentType,
              uint32_t op, uint64_t size, Answer<Upload> done) override {
    [swift_ upload:handle
               url:ns(url)
       contentType:contentType ? ns(*contentType) : nil
                op:op
              size:size
              done:^(NSString *error, NSInteger status, NSString *body) {
                done(text(error), Upload{static_cast<int>(status), text(body)});
              }];
  }

  void download(uint64_t handle, const std::string &url, uint32_t op, uint32_t chunk,
                Answer<int> done) override {
    [swift_ download:handle
                 url:ns(url)
                  op:op
               chunk:chunk
                done:^(NSString *error, NSInteger status) {
                  done(text(error), static_cast<int>(status));
                }];
  }

  void cancelDownload(uint64_t handle, uint32_t op) override {
    [swift_ cancelDownload:handle op:op];
  }

  void slotRead(const std::string &store, const std::string &name,
                const std::optional<std::string> &group,
                Answer<std::optional<std::vector<uint8_t>>> done) override {
    [swift_ slotRead:ns(store)
                name:ns(name)
               group:group ? ns(*group) : nil
                done:^(NSString *error, NSMutableData *secret) {
                  if (secret == nil) return done(text(error), std::nullopt);
                  const auto *bytes = static_cast<const uint8_t *>(secret.bytes);
                  done(text(error), std::vector<uint8_t>(bytes, bytes + secret.length));
                }];
  }

  void slotFill(const std::string &store, const std::string &name,
                const std::optional<std::string> &group, const std::vector<uint8_t> &secret,
                Done done) override {
    NSMutableData *lent = [NSMutableData dataWithBytes:secret.data() length:secret.size()];
    [swift_ slotFill:ns(store)
                name:ns(name)
               group:group ? ns(*group) : nil
              secret:lent
                done:^(NSString *error) {
                  done(text(error));
                }];
  }

  void fetch(const std::string &method, const std::string &url, const Headers &headers,
             std::optional<std::string> body, Answer<Fetched> done) override {
    NSMutableArray<NSString *> *names = [NSMutableArray arrayWithCapacity:headers.size()];
    NSMutableArray<NSString *> *values = [NSMutableArray arrayWithCapacity:headers.size()];
    for (const auto &[name, value] : headers) {
      [names addObject:ns(name)];
      [values addObject:ns(value)];
    }
    NSData *payload = body ? [NSData dataWithBytes:body->data() length:body->size()] : nil;
    [swift_ fetch:ns(method)
              url:ns(url)
            names:names
           values:values
             body:payload
             done:^(NSString *error, NSInteger status, NSArray<NSString *> *keys,
                    NSArray<NSString *> *entries, NSData *data, NSString *answered) {
               Fetched fetched;
               if (error == nil) {
                 fetched.status = static_cast<int>(status);
                 for (NSUInteger at = 0; at < keys.count && at < entries.count; at++) {
                   fetched.headers.emplace_back(text(keys[at]), text(entries[at]));
                 }
                 if (data.length > 0) {
                   fetched.body.assign(static_cast<const char *>(data.bytes), data.length);
                 }
                 fetched.url = text(answered);
               }
               done(text(error), std::move(fetched));
             }];
  }

#ifdef CONVEX_EMBEDDED_DIAGNOSTICS
  Memory memory() override {
    NSArray<NSNumber *> *read = [swift_ memory];
    if (read.count != 2) throw std::runtime_error("task_info(TASK_VM_INFO) failed");
    return Memory{"phys_footprint", read[0].doubleValue, read[1].doubleValue};
  }

  void hold(bool closed) override { [swift_ hold:closed]; }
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
