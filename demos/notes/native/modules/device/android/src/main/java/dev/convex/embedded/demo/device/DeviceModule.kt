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
import android.util.Base64
import android.util.Log
import android.view.KeyEvent
import android.view.KeyboardShortcutGroup
import android.view.Menu
import android.view.Window
import android.widget.EditText
import expo.modules.kotlin.Promise
import expo.modules.kotlin.exception.Exceptions
import expo.modules.kotlin.functions.Queues
import expo.modules.kotlin.modules.Module
import expo.modules.kotlin.modules.ModuleDefinition
import java.io.ByteArrayOutputStream
import java.io.File
import java.math.BigInteger
import java.security.AlgorithmParameters
import java.security.KeyFactory
import java.security.Signature
import java.security.spec.ECGenParameterSpec
import java.security.spec.ECParameterSpec
import java.security.spec.ECPrivateKeySpec
import java.util.UUID

private const val PICK = 0x6e6f
private const val NAME = "notes.name"
private const val URL = Base64.URL_SAFE or Base64.NO_PADDING or Base64.NO_WRAP

class DeviceModule : Module() {
  private var pending: Promise? = null

  private val context: Context
    get() = appContext.reactContext ?: throw Exceptions.ReactContextLost()

  override fun definition() = ModuleDefinition {
    Name("NotesDevice")

    Events("backspace")

    OnCreate { listen() }

    OnActivityEntersForeground { listen() }

    OnDestroy { (appContext.currentActivity?.window?.callback as? Keys)?.backspace = {} }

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

    // ES256 over `input` by the P-256 key whose scalar `key` holds, base64url: the JWS signature,
    // r and s, which WebCrypto writes in the browser and Hermes has no API for.
    Function("sign") { input: String, key: String ->
      val parameters = AlgorithmParameters.getInstance("EC")
      parameters.init(ECGenParameterSpec("secp256r1"))
      val curve = parameters.getParameterSpec(ECParameterSpec::class.java)
      val scalar = BigInteger(1, Base64.decode(key, URL))
      val private = KeyFactory.getInstance("EC").generatePrivate(ECPrivateKeySpec(scalar, curve))
      val signer = Signature.getInstance("SHA256withECDSA")
      signer.initSign(private)
      signer.update(input.toByteArray(Charsets.UTF_8))
      Base64.encodeToString(raw(signer.sign()), URL)
    }

    Function("name") { -> preferences().getString(NAME, null) }

    Function("remember") { name: String? ->
      preferences().edit().apply { if (name == null) remove(NAME) else putString(NAME, name) }.apply()
    }

    Function("log") { line: String -> Log.i("drill", line) }
  }

  /** Hands the activity's hardware Backspaces at a field's start to this module's JS listeners. */
  private fun listen() {
    val activity = appContext.currentActivity ?: return
    val window = activity.window
    val keys = window.callback as? Keys ?: Keys(activity, window.callback).also { window.callback = it }
    keys.backspace = { sendEvent("backspace") }
  }

  private fun preferences() = context.getSharedPreferences("notes", Context.MODE_PRIVATE)

  /** A DER `SEQUENCE { r, s }` as JWS writes it: r then s, each 32 bytes. */
  private fun raw(der: ByteArray): ByteArray {
    val out = ByteArray(64)
    var at = 2 + (if (der[1].toInt() and 0x80 != 0) der[1].toInt() and 0x7f else 0)
    for (half in 0..1) {
      val length = der[at + 1].toInt()
      val value = der.copyOfRange(at + 2, at + 2 + length).dropWhile { it == 0.toByte() }
      value.toByteArray().copyInto(out, 32 * half + 32 - value.size)
      at += 2 + length
    }
    return out
  }

  private fun jpeg(bytes: ByteArray): ByteArray {
    val bitmap = BitmapFactory.decodeByteArray(bytes, 0, bytes.size)
    val out = ByteArrayOutputStream()
    bitmap.compress(Bitmap.CompressFormat.JPEG, 90, out)
    return out.toByteArray()
  }
}

/**
 * The activity's window callback, telling [backspace] of a hardware Backspace pressed with the
 * caret at the start of a text field: React Native's `onKeyPress` hears only a soft keyboard's,
 * through its input connection, and a key event deletes nothing there, so no change reports it. A
 * soft keyboard's own key events carry [KeyEvent.FLAG_SOFT_KEYBOARD] and are left to `onKeyPress`.
 */
private class Keys(private val activity: Activity, private val inner: Window.Callback) : Window.Callback by inner {
  var backspace: () -> Unit = {}

  override fun dispatchKeyEvent(event: KeyEvent): Boolean {
    if (event.keyCode == KeyEvent.KEYCODE_DEL && event.action == KeyEvent.ACTION_DOWN &&
      event.flags and KeyEvent.FLAG_SOFT_KEYBOARD == 0
    ) {
      val field = activity.currentFocus as? EditText
      if (field != null && field.selectionStart == 0 && field.selectionEnd == 0) backspace()
    }
    return inner.dispatchKeyEvent(event)
  }

  override fun onProvideKeyboardShortcuts(data: MutableList<KeyboardShortcutGroup>?, menu: Menu?, deviceId: Int) =
    inner.onProvideKeyboardShortcuts(data, menu, deviceId)
}
