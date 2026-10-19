#include <android/asset_manager_jni.h>
#include <jni.h>

#include <cstdint>
#include <functional>
#include <limits>
#include <memory>
#include <mutex>
#include <optional>
#include <stdexcept>
#include <string>
#include <utility>
#include <vector>

#include "ConvexEmbeddedPlatform.h"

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

/// What the Kotlin side settles an operation with.
using Settled = std::function<void(bool ok, std::string text, double number)>;

jlong token(Settled settled) {
  return reinterpret_cast<jlong>(std::make_unique<Settled>(std::move(settled)).release());
}

/// What the Kotlin side answers a fetch with.
using Fetching = Answer<Fetched>;

/// An array of the UTF-8 texts `values` holds, each a Java byte array.
jobjectArray texts(JNIEnv *env, const std::vector<std::string> &values) {
  jclass type = env->FindClass("[B");
  fail(env);
  jobjectArray array = env->NewObjectArray(static_cast<jsize>(values.size()), type, nullptr);
  fail(env);
  for (size_t index = 0; index < values.size(); index++) {
    jbyteArray value = bytes(env, values[index]);
    env->SetObjectArrayElement(array, static_cast<jsize>(index), value);
    env->DeleteLocalRef(value);
  }
  return array;
}

std::vector<std::string> texts(JNIEnv *env, jobjectArray array) {
  std::vector<std::string> values;
  if (array == nullptr) return values;
  jsize length = env->GetArrayLength(array);
  for (jsize index = 0; index < length; index++) {
    auto value = static_cast<jbyteArray>(env->GetObjectArrayElement(array, index));
    values.push_back(text(env, value));
    env->DeleteLocalRef(value);
  }
  return values;
}

class AndroidPlatform final : public Platform {
  struct Ids {
    jmethodID resolve, assets, opened, closing, socketOpen, socketGone, socketSend, socketClose,
        exportFile, releaseFile, importBlob, exportBlob, upload, download, cancelDownload, fetch,
        memory, hold;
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
    found.assets = method("assets", "()Landroid/content/res/AssetManager;");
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
    found.cancelDownload = method("cancelDownload", "(JI)V");
    found.fetch = method("fetch", "([B[B[[B[[B[BJ)V");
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

  Origin origin() override {
    Scope scope;
    JNIEnv *env = scope.env();
    std::lock_guard<std::mutex> guard(assetsHeld_);
    if (assets_ == nullptr) {
      jobject assets = env->CallObjectMethod(platform, ids(env).assets);
      fail(env);
      assets_ = env->NewGlobalRef(assets);
      env->DeleteLocalRef(assets);
    }
    AAssetManager *manager = AAssetManager_fromJava(env, assets_);
    if (manager == nullptr) throw std::runtime_error("the application has no asset manager");
    return Origin{"", manager};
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
    std::vector<std::string> keys, entries;
    for (const auto &[name, value] : headers) {
      keys.push_back(name);
      entries.push_back(value);
    }
    jobjectArray names = texts(env, keys);
    jobjectArray values = texts(env, entries);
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

  void cancelDownload(uint64_t handle, uint32_t op) override {
    Scope scope;
    JNIEnv *env = scope.env();
    env->CallVoidMethod(platform, ids(env).cancelDownload, static_cast<jlong>(handle),
                        static_cast<jint>(op));
    fail(env);
  }

  void fetch(const std::string &method, const std::string &url, const Headers &headers,
             std::optional<std::string> body, Answer<Fetched> done) override {
    Scope scope;
    JNIEnv *env = scope.env();
    std::vector<std::string> keys, entries;
    for (const auto &[name, value] : headers) {
      keys.push_back(name);
      entries.push_back(value);
    }
    jlong answer =
        reinterpret_cast<jlong>(std::make_unique<Fetching>(std::move(done)).release());
    env->CallVoidMethod(platform, ids(env).fetch, bytes(env, method), bytes(env, url),
                        texts(env, keys), texts(env, entries),
                        body ? bytes(env, *body) : nullptr, answer);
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
  /// The application's `AssetManager`, held for the process, so the native manager a placing reads
  /// through outlives it.
  std::mutex assetsHeld_;
  jobject assets_ = nullptr;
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

/// Ends the fetch `token` names, once: `error` null with the response, else its failure.
JNIEXPORT void JNICALL Java_dev_convex_embedded_rn_Native_fetched(
    JNIEnv *env, jclass, jlong token, jbyteArray error, jint status, jbyteArray statusText,
    jobjectArray names, jobjectArray values, jbyteArray body, jbyteArray url) noexcept {
  std::unique_ptr<convex_embedded::Fetching> done(
      reinterpret_cast<convex_embedded::Fetching *>(token));
  if (error != nullptr) {
    (*done)(convex_embedded::text(env, error), convex_embedded::Fetched{});
    return;
  }
  convex_embedded::Fetched fetched;
  fetched.status = status;
  fetched.statusText = convex_embedded::text(env, statusText);
  std::vector<std::string> keys = convex_embedded::texts(env, names);
  std::vector<std::string> entries = convex_embedded::texts(env, values);
  for (size_t index = 0; index < keys.size() && index < entries.size(); index++) {
    fetched.headers.emplace_back(keys[index], entries[index]);
  }
  fetched.body = convex_embedded::text(env, body);
  fetched.url = convex_embedded::text(env, url);
  (*done)(std::string(), std::move(fetched));
}

}  // extern "C"
