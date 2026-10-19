#include <jni.h>

#include <algorithm>
#include <cstdint>
#include <cstring>
#include <functional>
#include <limits>
#include <memory>
#include <mutex>
#include <optional>
#include <stdexcept>
#include <string>
#include <utility>
#include <vector>

#include "ConvexEmbeddedBuffer.hpp"
#include "ConvexEmbeddedPlatform.h"
#include "convex_embedded_mobile.h"

namespace convex_embedded {

namespace {

JavaVM *vm = nullptr;
jobject platform = nullptr;

/// Raises the Java exception the call left pending as the C++ one the module settles with.
void fail(JNIEnv *env) {
  if (!env->ExceptionCheck()) return;
  jthrowable error = env->ExceptionOccurred();
  env->ExceptionClear();
  jclass type = env->GetObjectClass(error);
  jmethodID message = env->GetMethodID(type, "getMessage", "()Ljava/lang/String;");
  jstring detail = static_cast<jstring>(env->CallObjectMethod(error, message));
  std::string reason = "the Android platform failed";
  if (detail != nullptr) {
    const char *chars = env->GetStringUTFChars(detail, nullptr);
    if (chars != nullptr) {
      reason = chars;
      env->ReleaseStringUTFChars(detail, chars);
    }
  }
  env->ExceptionClear();
  throw std::runtime_error(reason);
}

/// The JNI environment of the calling thread, attached for the scope when it was not, and a local
/// frame that frees the references the scope made: a thread that reached Java from C++ runs no
/// native-method frame that would.
class Scope {
 public:
  Scope() {
    if (vm == nullptr || platform == nullptr) {
      throw std::runtime_error(
          "ConvexEmbeddedPackage did not run; rebuild the application so autolinking includes it.");
    }
    jint found = vm->GetEnv(reinterpret_cast<void **>(&env_), JNI_VERSION_1_6);
    if (found == JNI_EDETACHED) {
      if (vm->AttachCurrentThread(&env_, nullptr) != JNI_OK) {
        throw std::runtime_error("the thread could not attach to the Java VM");
      }
      attached_ = true;
    } else if (found != JNI_OK) {
      throw std::runtime_error("the Java VM does not give this thread an environment");
    }
    if (env_->PushLocalFrame(kLocals) != JNI_OK) {
      env_->ExceptionClear();
      if (attached_) vm->DetachCurrentThread();
      throw std::runtime_error("the Java VM has no room for local references");
    }
  }
  ~Scope() {
    env_->PopLocalFrame(nullptr);
    if (attached_) vm->DetachCurrentThread();
  }
  Scope(const Scope &) = delete;
  Scope &operator=(const Scope &) = delete;
  JNIEnv *env() const { return env_; }

 private:
  static constexpr jint kLocals = 32;

  JNIEnv *env_ = nullptr;
  bool attached_ = false;
};

/// The text `value` holds as the UTF-8 bytes of a Java array, which JNI's modified UTF-8 strings
/// would not carry for every character.
jbyteArray bytes(JNIEnv *env, const std::string &value) {
  if (value.size() > static_cast<size_t>(std::numeric_limits<jsize>::max())) {
    throw std::length_error("the text is longer than a Java array");
  }
  jbyteArray array = env->NewByteArray(static_cast<jsize>(value.size()));
  fail(env);
  env->SetByteArrayRegion(array, 0, static_cast<jsize>(value.size()),
                          reinterpret_cast<const jbyte *>(value.data()));
  return array;
}

std::string text(JNIEnv *env, jbyteArray array) {
  if (array == nullptr) return std::string();
  jsize length = env->GetArrayLength(array);
  std::string value(static_cast<size_t>(length), '\0');
  env->GetByteArrayRegion(array, 0, length, reinterpret_cast<jbyte *>(value.data()));
  return value;
}

void throwState(JNIEnv *env, const std::string &message) {
  jclass failure = env->FindClass("java/lang/IllegalStateException");
  if (failure != nullptr) env->ThrowNew(failure, message.c_str());
}

/// What the Kotlin side settles an operation with.
using Settled = std::function<void(bool ok, std::string text, double number)>;

jlong token(Settled settled) {
  return reinterpret_cast<jlong>(std::make_unique<Settled>(std::move(settled)).release());
}

class AndroidPlatform final : public Platform {
  struct Ids {
    jmethodID resolve, icu, opened, closing, socketOpen, socketGone, socketSend, socketClose,
        exportFile, releaseFile, importBlob, exportBlob, upload, download, abortDownloads, memory,
        hold;
  };

 public:
  /// Binds the Kotlin platform's methods on first use, since `ConvexEmbeddedPackage.attach` may
  /// run after the module is constructed.
  const Ids &ids(JNIEnv *env) {
    std::lock_guard<std::mutex> guard(binding_);
    if (bound_) return ids_;
    jclass type = env->GetObjectClass(platform);
    Ids &found = ids_;
    auto method = [&](const char *name, const char *signature) {
      jmethodID id = env->GetMethodID(type, name, signature);
      if (id == nullptr) {
        env->DeleteLocalRef(type);
        fail(env);
        throw std::runtime_error(std::string("the Android platform has no ") + name);
      }
      return id;
    };
    found.resolve = method("resolve", "([B)[B");
    found.icu = method("icu", "()[B");
    found.opened = method("opened", "(J)V");
    found.closing = method("closing", "(J)V");
    found.socketOpen = method("socketOpen", "(JI[B[[B[[BJ)V");
    found.socketGone = method("socketGone", "(JIJ)V");
    found.socketSend = method("socketSend", "(JI[B)V");
    found.socketClose = method("socketClose", "(JII[B)V");
    found.exportFile = method("exportFile", "(J[BIJ[BJ)V");
    found.releaseFile = method("releaseFile", "(J[B)V");
    found.importBlob = method("importBlob", "(J[BJJIIJ)V");
    found.exportBlob = method("exportBlob", "(J[BIJJ)V");
    found.upload = method("upload", "(J[B[BIJJ)V");
    found.download = method("download", "(J[BIIJ)V");
    found.abortDownloads = method("abortDownloads", "(J)V");
    found.memory = method("memory", "()[D");
    found.hold = method("hold", "(Z)V");
    env->DeleteLocalRef(type);
    bound_ = true;
    return ids_;
  }

  std::string resolve(const std::string &path) override {
    Scope scope;
    JNIEnv *env = scope.env();
    jbyteArray resolved =
        static_cast<jbyteArray>(env->CallObjectMethod(platform, ids(env).resolve, bytes(env, path)));
    fail(env);
    return text(env, resolved);
  }

  std::string icu() override {
    Scope scope;
    JNIEnv *env = scope.env();
    jbyteArray located = static_cast<jbyteArray>(env->CallObjectMethod(platform, ids(env).icu));
    fail(env);
    return text(env, located);
  }

  void opened(uint64_t handle) override {
    Scope scope;
    JNIEnv *env = scope.env();
    env->CallVoidMethod(platform, ids(env).opened, static_cast<jlong>(handle));
    fail(env);
  }

  void closing(uint64_t handle) override {
    Scope scope;
    JNIEnv *env = scope.env();
    env->CallVoidMethod(platform, ids(env).closing, static_cast<jlong>(handle));
    fail(env);
  }

  void socketOpen(uint64_t handle, uint32_t id, const std::string &url, const Headers &headers,
                  Done opened) override {
    Scope scope;
    JNIEnv *env = scope.env();
    jclass bytesType = env->FindClass("[B");
    fail(env);
    jobjectArray names = env->NewObjectArray(static_cast<jsize>(headers.size()), bytesType, nullptr);
    fail(env);
    jobjectArray values =
        env->NewObjectArray(static_cast<jsize>(headers.size()), bytesType, nullptr);
    fail(env);
    for (size_t index = 0; index < headers.size(); index++) {
      jbyteArray name = bytes(env, headers[index].first);
      jbyteArray value = bytes(env, headers[index].second);
      env->SetObjectArrayElement(names, static_cast<jsize>(index), name);
      env->SetObjectArrayElement(values, static_cast<jsize>(index), value);
      env->DeleteLocalRef(name);
      env->DeleteLocalRef(value);
    }
    env->CallVoidMethod(platform, ids(env).socketOpen, static_cast<jlong>(handle), static_cast<jint>(id),
                        bytes(env, url), names, values,
                        token([opened](bool ok, std::string error, double) {
                          opened(ok ? std::string() : error);
                        }));
    fail(env);
  }

  void socketGone(uint64_t handle, uint32_t id, std::function<void(std::string)> gone) override {
    Scope scope;
    JNIEnv *env = scope.env();
    env->CallVoidMethod(platform, ids(env).socketGone, static_cast<jlong>(handle),
                                static_cast<jint>(id),
                                token([gone](bool, std::string reason, double) { gone(reason); }));
    fail(env);
  }

  void socketSend(uint64_t handle, uint32_t id, const std::string &message) override {
    Scope scope;
    JNIEnv *env = scope.env();
    env->CallVoidMethod(platform, ids(env).socketSend, static_cast<jlong>(handle), static_cast<jint>(id),
                        bytes(env, message));
    fail(env);
  }

  void socketClose(uint64_t handle, uint32_t id, int code, const std::string &reason) override {
    Scope scope;
    JNIEnv *env = scope.env();
    env->CallVoidMethod(platform, ids(env).socketClose, static_cast<jlong>(handle), static_cast<jint>(id),
                        static_cast<jint>(code), bytes(env, reason));
    fail(env);
  }

  void exportFile(uint64_t handle, const std::string &key, uint32_t op, uint64_t size,
                  std::optional<std::string> contentType,
                  Answer<std::optional<std::string>> done) override {
    Scope scope;
    JNIEnv *env = scope.env();
    env->CallVoidMethod(
        platform, ids(env).exportFile, static_cast<jlong>(handle), bytes(env, key), static_cast<jint>(op),
        static_cast<jlong>(size), contentType ? bytes(env, *contentType) : nullptr,
        token([done](bool ok, std::string url, double) {
          if (!ok) return done(url, std::nullopt);
          done(std::string(), url.empty() ? std::nullopt : std::optional(url));
        }));
    fail(env);
  }

  void releaseFile(uint64_t handle, const std::string &url) override {
    Scope scope;
    JNIEnv *env = scope.env();
    env->CallVoidMethod(platform, ids(env).releaseFile, static_cast<jlong>(handle), bytes(env, url));
    fail(env);
  }

  void importBlob(uint64_t handle, const std::string &blobId, uint64_t offset, uint64_t size,
                  uint32_t op, uint32_t chunk, Done done) override {
    Scope scope;
    JNIEnv *env = scope.env();
    env->CallVoidMethod(platform, ids(env).importBlob, static_cast<jlong>(handle), bytes(env, blobId),
                        static_cast<jlong>(offset), static_cast<jlong>(size),
                        static_cast<jint>(op), static_cast<jint>(chunk),
                        token([done](bool ok, std::string error, double) {
                          done(ok ? std::string() : error);
                        }));
    fail(env);
  }

  void exportBlob(uint64_t handle, const std::string &key, uint32_t op, uint64_t size,
                  Answer<Blob> done) override {
    Scope scope;
    JNIEnv *env = scope.env();
    env->CallVoidMethod(
        platform, ids(env).exportBlob, static_cast<jlong>(handle), bytes(env, key), static_cast<jint>(op),
        static_cast<jlong>(size), token([done](bool ok, std::string answer, double length) {
          if (!ok) return done(answer, Blob{});
          Blob blob;
          if (length < 0) {
            blob.refused = answer;
          } else if (!answer.empty()) {
            blob.present = true;
            blob.id = answer;
            blob.size = length;
          }
          done(std::string(), blob);
        }));
    fail(env);
  }

  void upload(uint64_t handle, const std::string &url, std::optional<std::string> contentType,
              uint32_t op, uint64_t size, Answer<Upload> done) override {
    Scope scope;
    JNIEnv *env = scope.env();
    env->CallVoidMethod(platform, ids(env).upload, static_cast<jlong>(handle), bytes(env, url),
                        contentType ? bytes(env, *contentType) : nullptr, static_cast<jint>(op),
                        static_cast<jlong>(size),
                        token([done](bool ok, std::string body, double status) {
                          if (!ok) return done(body, Upload{});
                          done(std::string(), Upload{static_cast<int>(status), body});
                        }));
    fail(env);
  }

  void download(uint64_t handle, const std::string &url, uint32_t op, uint32_t chunk,
                Answer<int> done) override {
    Scope scope;
    JNIEnv *env = scope.env();
    env->CallVoidMethod(platform, ids(env).download, static_cast<jlong>(handle), bytes(env, url),
                        static_cast<jint>(op), static_cast<jint>(chunk),
                        token([done](bool ok, std::string error, double status) {
                          if (!ok) return done(error, 0);
                          done(std::string(), static_cast<int>(status));
                        }));
    fail(env);
  }

  void abortDownloads(uint64_t handle) override {
    Scope scope;
    JNIEnv *env = scope.env();
    env->CallVoidMethod(platform, ids(env).abortDownloads, static_cast<jlong>(handle));
    fail(env);
  }

  Memory memory() override {
    Scope scope;
    JNIEnv *env = scope.env();
    jdoubleArray read = static_cast<jdoubleArray>(env->CallObjectMethod(platform, ids(env).memory));
    fail(env);
    if (read == nullptr) throw std::runtime_error("the Android platform reported no memory");
    jdouble values[2] = {0, 0};
    env->GetDoubleArrayRegion(read, 0, 2, values);
    fail(env);
    return Memory{"VmRSS", values[0], values[1]};
  }

  void hold(bool closed) override {
    Scope scope;
    JNIEnv *env = scope.env();
    env->CallVoidMethod(platform, ids(env).hold, static_cast<jboolean>(closed));
    fail(env);
  }

 private:
  std::mutex binding_;
  bool bound_ = false;
  Ids ids_{};
};

}  // namespace

std::shared_ptr<Platform> Platform::open() { return std::make_shared<AndroidPlatform>(); }

}  // namespace convex_embedded

extern "C" {

/// Hands the module the Kotlin platform (`ConvexEmbeddedPackage` makes it where React Native
/// creates its packages), which every operation of the C++ module reaches from here.
JNIEXPORT void JNICALL Java_dev_convex_embedded_rn_Native_attach(JNIEnv *env, jclass,
                                                                 jobject instance) noexcept {
  env->GetJavaVM(&convex_embedded::vm);
  if (convex_embedded::platform != nullptr) env->DeleteGlobalRef(convex_embedded::platform);
  convex_embedded::platform = env->NewGlobalRef(instance);
}

/// Ends the operation `token` names, once.
JNIEXPORT void JNICALL Java_dev_convex_embedded_rn_Native_settle(JNIEnv *env, jclass, jlong token,
                                                                 jboolean ok, jbyteArray text,
                                                                 jdouble number) noexcept {
  std::unique_ptr<convex_embedded::Settled> settled(
      reinterpret_cast<convex_embedded::Settled *>(token));
  (*settled)(ok == JNI_TRUE, convex_embedded::text(env, text), number);
}

/// Hands the replication driver one frame of `socket`, waiting until it took it on its credit;
/// whether it still reads. Only the socket's reader thread calls it. The frame is copied first: a
/// pinned array would stay pinned for the whole wait.
JNIEXPORT jboolean JNICALL Java_dev_convex_embedded_rn_Native_frame(JNIEnv *env, jclass,
                                                                    jlong handle, jint socket,
                                                                    jbyteArray message) noexcept {
  std::string frame = convex_embedded::text(env, message);
  convex_embedded::Buffer error;
  bool accepted = cem_frame(static_cast<uint64_t>(handle), static_cast<uint32_t>(socket),
                            reinterpret_cast<const uint8_t *>(frame.data()), frame.size(),
                            error.out());
  if (!error.empty()) {
    convex_embedded::throwState(env, error.text());
    return JNI_FALSE;
  }
  return accepted ? JNI_TRUE : JNI_FALSE;
}

/// Hands the replication client the device's reachability; a store already closed ignores it, as
/// the platform's network callback may outlive it by one call.
JNIEXPORT void JNICALL Java_dev_convex_embedded_rn_Native_network(JNIEnv *, jclass, jlong handle,
                                                                  jboolean online) noexcept {
  convex_embedded::Buffer error;
  CemNetworkInput input{online == JNI_TRUE};
  cem_network(static_cast<uint64_t>(handle), &input, error.out());
}

/// Writes the `size` bytes the transfer `op` reads to `path`; whether the store held them all.
JNIEXPORT jboolean JNICALL Java_dev_convex_embedded_rn_Native_exportFile(
    JNIEnv *env, jclass, jlong handle, jint op, jlong size, jbyteArray path) noexcept {
  if (size < 0) {
    convex_embedded::throwState(env, "the file's size is out of range");
    return JNI_FALSE;
  }
  std::string target = convex_embedded::text(env, path);
  convex_embedded::Buffer error;
  bool exported = cem_export_file(static_cast<uint64_t>(handle), static_cast<uint32_t>(op),
                                  static_cast<uint64_t>(size), target.c_str(), error.out());
  if (!error.empty()) {
    convex_embedded::throwState(env, error.text());
    return JNI_FALSE;
  }
  return exported ? JNI_TRUE : JNI_FALSE;
}

/// The `index`th chunk of what the POST `op` sends, in a direct buffer the JVM owns ready to read,
/// or null past the last. It is copied into `reuse` when that holds as many bytes, so a transfer
/// allocates one buffer for its chunks of one size.
JNIEXPORT jobject JNICALL Java_dev_convex_embedded_rn_Native_transferChunk(
    JNIEnv *env, jclass, jlong handle, jint op, jint index, jobject reuse) noexcept {
  convex_embedded::Buffer error;
  uintptr_t start = 0;
  convex_embedded::Buffer chunk(cem_transfer_chunk(static_cast<uint64_t>(handle),
                                                   static_cast<uint32_t>(op),
                                                   static_cast<uint32_t>(index), &start,
                                                   error.out()));
  if (!error.empty()) {
    convex_embedded::throwState(env, error.text());
    return nullptr;
  }
  if (chunk.data() == nullptr) return nullptr;
  if (start > chunk.size() ||
      chunk.size() - start > static_cast<size_t>(std::numeric_limits<jint>::max())) {
    convex_embedded::throwState(env, "the chunk is out of range");
    return nullptr;
  }
  const uint8_t *data = chunk.data() + start;
  size_t length = chunk.size() - start;
  jobject buffer = nullptr;
  if (reuse != nullptr && env->GetDirectBufferCapacity(reuse) >= static_cast<jlong>(length)) {
    buffer = reuse;
  } else {
    jclass type = env->FindClass("java/nio/ByteBuffer");
    if (type == nullptr) return nullptr;
    jmethodID allocate = env->GetStaticMethodID(type, "allocateDirect", "(I)Ljava/nio/ByteBuffer;");
    buffer = env->CallStaticObjectMethod(type, allocate, static_cast<jint>(length));
  }
  if (buffer != nullptr) {
    void *target = env->GetDirectBufferAddress(buffer);
    if (target == nullptr) {
      convex_embedded::throwState(env, "the buffer has no memory");
      return nullptr;
    }
    if (length > 0) std::memcpy(target, data, length);
    jclass type = env->GetObjectClass(buffer);
    jmethodID clear = env->GetMethodID(type, "clear", "()Ljava/nio/Buffer;");
    jmethodID limit = clear == nullptr ? nullptr : env->GetMethodID(type, "limit", "(I)Ljava/nio/Buffer;");
    if (limit == nullptr) return nullptr;
    env->CallObjectMethod(buffer, clear);
    env->CallObjectMethod(buffer, limit, static_cast<jint>(length));
  }
  return buffer;
}

/// Appends the first `length` bytes of the direct buffer `piece`, one piece a download received,
/// to the stage the read `op` fills; the module refills the same buffer for the next.
JNIEXPORT void JNICALL Java_dev_convex_embedded_rn_Native_transferAppend(
    JNIEnv *env, jclass, jlong handle, jint op, jobject piece, jint length) noexcept {
  const void *data = piece == nullptr ? nullptr : env->GetDirectBufferAddress(piece);
  if (data == nullptr || length < 0 || env->GetDirectBufferCapacity(piece) < length) {
    convex_embedded::throwState(env, "the piece is not a buffer of that length");
    return;
  }
  convex_embedded::Buffer failure(cem_transfer_append(
      static_cast<uint64_t>(handle), static_cast<uint32_t>(op),
      static_cast<const uint8_t *>(data), static_cast<uintptr_t>(length)));
  if (!failure.empty()) convex_embedded::throwState(env, failure.text());
}

/// Appends the `size` bytes at `offset` of `data`, the array React Native's blob module holds a
/// Blob's bytes in, to the stage the transfer `op` fills, in pieces of `chunk` bytes.
JNIEXPORT void JNICALL Java_dev_convex_embedded_rn_Native_fileImport(
    JNIEnv *env, jclass, jlong handle, jint op, jbyteArray data, jint offset, jint size,
    jint chunk) noexcept {
  if (data == nullptr || chunk <= 0 || offset < 0 || size < 0 ||
      static_cast<jlong>(offset) + size > env->GetArrayLength(data)) {
    convex_embedded::throwState(env, "the Blob's range is out of range");
    return;
  }
  std::vector<jbyte> piece(static_cast<size_t>(std::min(chunk, size)));
  for (jint at = 0; at < size;) {
    jint length = std::min(chunk, size - at);
    env->GetByteArrayRegion(data, offset + at, length, piece.data());
    if (env->ExceptionCheck()) return;
    convex_embedded::Buffer failure(
        cem_transfer_append(static_cast<uint64_t>(handle), static_cast<uint32_t>(op),
                            reinterpret_cast<const uint8_t *>(piece.data()),
                            static_cast<uintptr_t>(length)));
    if (!failure.empty()) {
      convex_embedded::throwState(env, failure.text());
      return;
    }
    at += length;
  }
}

/// Reads the `size` bytes the transfer `op` reads into `target`, which holds exactly that many, a
/// chunk at a time; whether they were all there, a file deleted between two chunks reading as
/// absent.
JNIEXPORT jboolean JNICALL Java_dev_convex_embedded_rn_Native_fileFill(
    JNIEnv *env, jclass, jlong handle, jint op, jlong size, jbyteArray target) noexcept {
  if (target == nullptr || static_cast<jlong>(env->GetArrayLength(target)) != size) {
    convex_embedded::throwState(env, "the array cannot hold the file's bytes");
    return JNI_FALSE;
  }
  jlong at = 0;
  for (uint32_t index = 0;; index++) {
    convex_embedded::Buffer error;
    uintptr_t start = 0;
    convex_embedded::Buffer chunk(cem_transfer_chunk(static_cast<uint64_t>(handle),
                                                     static_cast<uint32_t>(op), index, &start,
                                                     error.out()));
    if (!error.empty()) {
      convex_embedded::throwState(env, error.text());
      return JNI_FALSE;
    }
    if (chunk.data() == nullptr) break;
    if (start > chunk.size()) {
      convex_embedded::throwState(env, "the chunk is out of range");
      return JNI_FALSE;
    }
    jlong length = static_cast<jlong>(chunk.size() - start);
    if (length > size - at) {
      convex_embedded::throwState(env, "the file is longer than its array");
      return JNI_FALSE;
    }
    env->SetByteArrayRegion(target, static_cast<jsize>(at), static_cast<jsize>(length),
                            reinterpret_cast<const jbyte *>(chunk.data() + start));
    at += length;
  }
  return at == size ? JNI_TRUE : JNI_FALSE;
}

}  // extern "C"
