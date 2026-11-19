package dev.convex.embedded

import android.security.keystore.KeyGenParameterSpec
import android.security.keystore.KeyProperties
import android.system.Os
import android.system.OsConstants
import java.io.File
import java.io.FileNotFoundException
import java.io.FileOutputStream
import java.security.KeyStore
import javax.crypto.Cipher
import javax.crypto.KeyGenerator
import javax.crypto.SecretKey
import javax.crypto.spec.GCMParameterSpec

/**
 * The Android host's secret slot (docs/spec/sync/keys.yaml, Slot): each slot a file beside the store
 * at [store], its seed sealed with AES-GCM under one key the Android Keystore holds and never lets
 * leave it, the slot's name its additional data. A slot is written whole apart from it, synced, and
 * renamed into place, so it is absent or whole: one shorter than a whole slot was never filled, and
 * one sealed under a Keystore key this device does not hold (a backup restored to another device)
 * can never be read; each reads empty and is filled again. A slot that holds a seed this device can
 * read is never written again.
 */
internal class Slot(private val store: String) {
  /** What the slot [name] holds, null when it is empty. */
  fun read(name: String): ByteArray? {
    val sealed = try {
      file(name).readBytes()
    } catch (_: FileNotFoundException) {
      return null
    }
    if (sealed.size < WHOLE) return null
    val key = held() ?: return null
    val cipher = Cipher.getInstance(CIPHER)
    cipher.init(Cipher.DECRYPT_MODE, key, GCMParameterSpec(TAG, sealed, 0, NONCE))
    cipher.updateAAD(name.toByteArray())
    return cipher.doFinal(sealed, NONCE, sealed.size - NONCE)
  }

  /** Writes [secret] to the empty slot [name], synced to the disk before it returns. */
  fun fill(name: String, secret: ByteArray) {
    val file = file(name)
    val held = held()
    if (held != null && file.length() >= WHOLE) throw IllegalStateException("the slot already holds a key")
    val cipher = Cipher.getInstance(CIPHER)
    cipher.init(Cipher.ENCRYPT_MODE, held ?: generate())
    cipher.updateAAD(name.toByteArray())
    val sealed = cipher.doFinal(secret)
    val apart = File("${file.path}.filling")
    FileOutputStream(apart).use { out ->
      out.write(cipher.iv)
      out.write(sealed)
      out.fd.sync()
    }
    Os.rename(apart.path, file.path)
    val directory = Os.open(file.absoluteFile.parent, OsConstants.O_RDONLY, 0)
    try {
      Os.fsync(directory)
    } finally {
      Os.close(directory)
    }
  }

  private fun file(name: String) = File("$store-slot-$name")

  private fun held(): SecretKey? {
    val keys = KeyStore.getInstance(KEYSTORE).apply { load(null) }
    return (keys.getEntry(ALIAS, null) as? KeyStore.SecretKeyEntry)?.secretKey
  }

  private fun generate(): SecretKey {
    val generator = KeyGenerator.getInstance(KeyProperties.KEY_ALGORITHM_AES, KEYSTORE)
    generator.init(
      KeyGenParameterSpec.Builder(ALIAS, KeyProperties.PURPOSE_ENCRYPT or KeyProperties.PURPOSE_DECRYPT)
        .setBlockModes(KeyProperties.BLOCK_MODE_GCM)
        .setEncryptionPaddings(KeyProperties.ENCRYPTION_PADDING_NONE)
        .setKeySize(256)
        .build(),
    )
    return generator.generateKey()
  }

  private companion object {
    const val KEYSTORE = "AndroidKeyStore"
    const val ALIAS = "dev.convex.embedded.slot"
    const val CIPHER = "AES/GCM/NoPadding"
    const val NONCE = 12
    const val TAG = 128
    /** A whole slot: the nonce, the sealed 32-byte seed and the tag. */
    const val WHOLE = NONCE + 32 + TAG / 8
  }
}
