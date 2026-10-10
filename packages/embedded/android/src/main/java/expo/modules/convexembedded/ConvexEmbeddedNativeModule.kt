package expo.modules.convexembedded

import dev.convex.embedded.mobile.Native
import expo.modules.kotlin.exception.CodedException
import expo.modules.kotlin.jni.NativeArrayBuffer
import expo.modules.kotlin.modules.Module
import expo.modules.kotlin.modules.ModuleDefinition
import expo.modules.kotlin.sharedobjects.SharedObject
import android.webkit.MimeTypeMap
import java.io.File
import java.net.URI
import java.util.UUID

class ConvexEmbeddedNativeModule : Module() {
  override fun definition() = ModuleDefinition {
    Name("ConvexEmbeddedNative")

    Function("bridgeContractId") {
      Native.bridgeContractId()
    }

    Function("wireContractId") {
      Native.wireContractId()
    }

    Function("storageBindingContractId") {
      Native.storageBindingContractId()
    }

    AsyncFunction("open") { path: String, selectorKey: String, defaultIdentityKey: String ->
      val context = appContext.reactContext
        ?: throw NativeStoreException("React context is unavailable while opening storage.")
      val requested = File(path)
      val resolved = if (requested.isAbsolute) requested else File(
        File(context.filesDir, "convex-embedded"),
        path,
      )
      resolved.parentFile?.let { parent ->
        if (!parent.exists() && !parent.mkdirs()) {
          throw NativeStoreException("Could not create the native storage directory.")
        }
      }
      val handle = Native.open(
        resolved.absolutePath,
        selectorKey,
        defaultIdentityKey,
      )
      if (handle == 0L) throw NativeStoreException("Rust storage could not open the database.")
      ConvexEmbeddedNativeStore(appContext, handle, Files.open(context.cacheDir))
    }

    AsyncFunction("delete") { path: String ->
      val context = appContext.reactContext
        ?: throw NativeStoreException("React context is unavailable while deleting storage.")
      val requested = File(path)
      val resolved = if (requested.isAbsolute) requested else File(
        File(context.filesDir, "convex-embedded"),
        path,
      )
      Native.delete(resolved.absolutePath)
    }

    Class("Store", ConvexEmbeddedNativeStore::class) {
      AsyncFunction("call") { store: ConvexEmbeddedNativeStore, request: ByteArray ->
        store.call(request)
      }.runOnQueue(appContext.backgroundCoroutineScope)
      // A sync-mode call: the library answers it on this thread under the store's lock.
      Function("callSync") { store: ConvexEmbeddedNativeStore, request: ByteArray ->
        store.call(request)
      }
      Function("clockRead") { store: ConvexEmbeddedNativeStore ->
        store.clockRead()
      }
      AsyncFunction("exportFile") { store: ConvexEmbeddedNativeStore, key: String, contentType: String? ->
        store.exportFile(key, contentType)
      }.runOnQueue(appContext.backgroundCoroutineScope)
      Function("releaseFile") { store: ConvexEmbeddedNativeStore, url: String ->
        store.files.release(url)
      }
      AsyncFunction("close") { store: ConvexEmbeddedNativeStore ->
        store.close()
      }.runOnQueue(appContext.backgroundCoroutineScope)
    }
  }
}

class ConvexEmbeddedNativeStore(
  appContext: expo.modules.kotlin.AppContext,
  private var handle: Long,
  val files: Files,
) : SharedObject(appContext) {
  // The reply crosses to JavaScript as an ArrayBuffer over the direct buffer the library wrote.
  fun call(request: ByteArray): NativeArrayBuffer {
    val current = openHandle()
    return NativeArrayBuffer.wrap(Native.call(current, request))
  }

  fun clockRead(): Double = Native.clockRead(openHandle())

  /** A `file://` URL of the file `key` names, or null when the store holds no bytes for it. */
  fun exportFile(key: String, contentType: String?): String? {
    val file = files.next(contentType)
    return if (Native.exportFile(openHandle(), key, file.absolutePath)) file.toURI().toString() else null
  }

  @Synchronized
  fun close() {
    val current = handle
    if (current == 0L) return
    handle = 0
    files.clear()
    Native.close(current)
  }

  override fun sharedObjectDidRelease() {
    close()
  }

  @Synchronized
  private fun openHandle(): Long {
    if (handle == 0L) throw NativeStoreException("Native store is closed.")
    return handle
  }
}

/**
 * The files `getUrl` handed out for one store, in a cache directory of its own. Each lives until
 * the runtime releases its URL (no watch names it, its file was deleted, or the partition moved)
 * or the store closes; a process starts by removing what an earlier one left.
 */
class Files private constructor(private val directory: File) {
  fun next(contentType: String?): File {
    directory.mkdirs()
    val extension = contentType?.let { MimeTypeMap.getSingleton().getExtensionFromMimeType(it) }
    val name = UUID.randomUUID().toString()
    return File(directory, if (extension == null) name else "$name.$extension")
  }

  fun release(url: String) {
    val file = File(URI(url))
    if (file.parentFile == directory) file.delete()
  }

  fun clear() {
    directory.deleteRecursively()
  }

  companion object {
    private var swept = false

    @Synchronized
    fun open(cache: File): Files {
      val root = File(cache, "convex-embedded/files")
      if (!swept) {
        root.deleteRecursively()
        swept = true
      }
      return Files(File(root, UUID.randomUUID().toString()))
    }
  }
}

private class NativeStoreException(message: String) : CodedException(message)
