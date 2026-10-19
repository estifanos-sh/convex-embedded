#import <Foundation/Foundation.h>
#import <React/RCTBridge.h>

#include <stdexcept>

#include "ConvexEmbeddedPlatform.h"

/// `RCTBridge`'s current bridge, which bridgeless mode keeps as its bridge proxy: the one way to
/// reach a module by name from a C++ TurboModule, which is handed none.
@interface RCTBridge (ConvexEmbeddedCurrent)
+ (instancetype)currentBridge;
@end

#if __has_include("ConvexEmbeddedNative/ConvexEmbeddedNative-Swift.h")
#import "ConvexEmbeddedNative/ConvexEmbeddedNative-Swift.h"
#else
#import "ConvexEmbeddedNative-Swift.h"
#endif

namespace convex_embedded {

namespace {

NSString *ns(const std::string &text) { return [NSString stringWithUTF8String:text.c_str()] ?: @""; }

std::string text(NSString *value) { return value == nil ? std::string() : std::string(value.UTF8String); }

/// The platform of iOS: URLSession's sockets and transfers, written in Swift
/// (`ConvexEmbeddedApple.swift`), which this wraps for the C++ module.
class ApplePlatform final : public Platform {
 public:
  ApplePlatform()
      : swift_([[ConvexEmbeddedApple alloc] initWithBlobs:^NSObject * {
          return (NSObject *)[[RCTBridge currentBridge] moduleForName:@"BlobModule"];
        }]) {}

  std::string resolve(const std::string &path) override {
    NSError *error = nil;
    NSString *resolved = [swift_ resolve:ns(path) error:&error];
    if (resolved == nil) throw std::runtime_error(text(error.localizedDescription));
    return text(resolved);
  }

  void opened(uint64_t handle) override {
    NSError *error = nil;
    if (![swift_ opened:handle error:&error]) {
      throw std::runtime_error(text(error.localizedDescription));
    }
  }

  void closing(uint64_t handle) override { [swift_ closing:handle]; }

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

  void socketGone(uint64_t handle, uint32_t id, std::function<void(std::string)> gone) override {
    [swift_ socketGone:handle id:id gone:^(NSString *reason) { gone(text(reason)); }];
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

  void abortDownloads(uint64_t handle) override { [swift_ abortDownloads:handle]; }

  Memory memory() override {
    NSArray<NSNumber *> *read = [swift_ memory];
    if (read.count != 2) throw std::runtime_error("task_info(TASK_VM_INFO) failed");
    return Memory{"phys_footprint", read[0].doubleValue, read[1].doubleValue};
  }

  void hold(bool closed) override { [swift_ hold:closed]; }

 private:
  ConvexEmbeddedApple *swift_;
};

}  // namespace

std::shared_ptr<Platform> Platform::open() { return std::make_shared<ApplePlatform>(); }

}  // namespace convex_embedded
