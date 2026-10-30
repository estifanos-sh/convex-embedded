package dev.convex.embedded.demo.device

import android.app.Activity
import android.content.ClipData
import android.content.ClipboardManager
import android.content.Context
import android.content.Intent
import android.graphics.Bitmap
import android.graphics.BitmapFactory
import android.os.Build
import android.provider.MediaStore
import expo.modules.kotlin.Promise
import expo.modules.kotlin.exception.Exceptions
import expo.modules.kotlin.functions.Queues
import expo.modules.kotlin.modules.Module
import expo.modules.kotlin.modules.ModuleDefinition
import java.io.ByteArrayOutputStream
import java.io.File
import java.util.UUID

private const val PICK = 0x6e6f

/** The system photo picker and clipboard, which React Native does not reach on its own. */
class DeviceModule : Module() {
  private var pending: Promise? = null

  private val context: Context
    get() = appContext.reactContext ?: throw Exceptions.ReactContextLost()

  override fun definition() = ModuleDefinition {
    Name("NotesDevice")

    AsyncFunction("pick") { promise: Promise ->
      val activity = appContext.currentActivity ?: throw Exceptions.MissingActivity()
      pending?.resolve(null)
      pending = promise
      val intent =
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU) {
          Intent(MediaStore.ACTION_PICK_IMAGES)
        } else {
          Intent(Intent.ACTION_GET_CONTENT).setType("image/*")
        }
      activity.startActivityForResult(intent, PICK)
    }.runOnQueue(Queues.MAIN)

    OnActivityResult { _, payload ->
      if (payload.requestCode != PICK) return@OnActivityResult
      val promise = pending ?: return@OnActivityResult
      pending = null
      val uri = payload.data?.data
      if (payload.resultCode != Activity.RESULT_OK || uri == null) {
        promise.resolve(null)
        return@OnActivityResult
      }
      try {
        val read = context.contentResolver.openInputStream(uri)?.use { it.readBytes() }
          ?: return@OnActivityResult promise.reject("E_PICKER", "The picked image could not be read.", null)
        val bounds = BitmapFactory.Options().apply { inJustDecodeBounds = true }
        BitmapFactory.decodeByteArray(read, 0, read.size, bounds)
        val given = context.contentResolver.getType(uri) ?: bounds.outMimeType ?: "image/jpeg"
        // A format the web and iOS may not show (HEIC) is stored as JPEG.
        val kept = given in setOf("image/jpeg", "image/png", "image/gif", "image/webp")
        val type = if (kept) given else "image/jpeg"
        val bytes = if (kept) read else jpeg(read)
        val token = UUID.randomUUID().toString()
        val ext = type.substringAfter('/').replace("jpeg", "jpg")
        val file = File(context.cacheDir, "$token.$ext")
        file.writeBytes(bytes)
        promise.resolve(
          mapOf(
            "uri" to "file://${file.absolutePath}",
            "path" to file.absolutePath,
            "token" to token,
            "name" to "Image.$ext",
            "contentType" to type,
            "width" to bounds.outWidth.toDouble(),
            "height" to bounds.outHeight.toDouble(),
          ),
        )
      } catch (error: Exception) {
        promise.reject("E_PICKER", error.message ?: "The picked image could not be read.", error)
      }
    }

    Function("bytes") { path: String -> File(path).readBytes() }

    Function("copy") { text: String ->
      val clipboard = context.getSystemService(Context.CLIPBOARD_SERVICE) as ClipboardManager
      clipboard.setPrimaryClip(ClipData.newPlainText("Blocks", text))
    }
  }

  private fun jpeg(bytes: ByteArray): ByteArray {
    val bitmap = BitmapFactory.decodeByteArray(bytes, 0, bytes.size)
    val out = ByteArrayOutputStream()
    bitmap.compress(Bitmap.CompressFormat.JPEG, 90, out)
    return out.toByteArray()
  }
}
