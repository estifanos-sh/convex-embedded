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
import android.util.Log
import android.view.KeyEvent
import android.view.KeyboardShortcutGroup
import android.view.Menu
import android.view.View
import android.view.ViewTreeObserver
import android.view.Window
import android.widget.EditText
import androidx.credentials.GetCredentialRequest
import androidx.credentials.GetCredentialResponse
import androidx.credentials.GetPublicKeyCredentialOption
import androidx.credentials.PendingGetCredentialRequest
import androidx.credentials.PublicKeyCredential
import androidx.credentials.pendingGetCredentialRequest
import expo.modules.kotlin.Promise
import expo.modules.kotlin.exception.Exceptions
import expo.modules.kotlin.functions.Queues
import expo.modules.kotlin.modules.Module
import expo.modules.kotlin.modules.ModuleDefinition
import java.io.ByteArrayOutputStream
import java.io.File
import java.util.UUID

private const val PICK = 0x6e6f

class DeviceModule : Module() {
  private var pending: Promise? = null

  /** The sign-in field's passkey request, while one is offered. */
  private var autofill: Autofill? = null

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

    Function("autofillAvailable") { Build.VERSION.SDK_INT >= 35 }

    AsyncFunction("autofill") { options: String, promise: Promise ->
      autofill?.cancel()
      val activity = appContext.currentActivity ?: throw Exceptions.MissingActivity()
      val offered = Autofill(activity, options, promise) { ended -> if (autofill === ended) autofill = null }
      autofill = offered
      offered.open()
    }.runOnQueue(Queues.MAIN)

    AsyncFunction("cancelAutofill") { autofill?.cancel() }.runOnQueue(Queues.MAIN)

    Function("bytes") { path: String -> File(path).readBytes() }

    Function("copy") { text: String ->
      val clipboard = context.getSystemService(Context.CLIPBOARD_SERVICE) as ClipboardManager
      clipboard.setPrimaryClip(ClipData.newPlainText("Blocks", text))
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

/**
 * A passkey request offered in the focused text field's autofill suggestions (Android 15+), as
 * Credential Manager's [PendingGetCredentialRequest] on that field, moving with the focus: the
 * passkey chosen answers the promise with its WebAuthn JSON. [cancel] takes it off the field and
 * rejects with `E_ABORTED`.
 */
private class Autofill(
  private val activity: Activity,
  options: String,
  private val promise: Promise,
  private val ended: (Autofill) -> Unit,
) : ViewTreeObserver.OnGlobalFocusChangeListener {
  private val request = PendingGetCredentialRequest(
    GetCredentialRequest(listOf(GetPublicKeyCredentialOption(options))),
  ) { response -> answered(response) }
  private var field: EditText? = null

  fun open() {
    activity.window.decorView.viewTreeObserver.addOnGlobalFocusChangeListener(this)
    attach(activity.currentFocus)
  }

  override fun onGlobalFocusChanged(oldFocus: View?, newFocus: View?) = attach(newFocus)

  fun cancel() {
    close()
    promise.reject("E_ABORTED", "The passkey request ended.", null)
  }

  private fun attach(view: View?) {
    if (view !is EditText || view === field) return
    field?.pendingGetCredentialRequest = null
    view.pendingGetCredentialRequest = request
    field = view
  }

  private fun answered(response: GetCredentialResponse) {
    close()
    when (val credential = response.credential) {
      is PublicKeyCredential -> promise.resolve(credential.authenticationResponseJson)
      else -> promise.reject("E_PASSKEY", "The passkey was not used.", null)
    }
  }

  private fun close() {
    activity.window.decorView.viewTreeObserver.removeOnGlobalFocusChangeListener(this)
    field?.pendingGetCredentialRequest = null
    field = null
    ended(this)
  }
}
