package dev.convex.embedded.platform

import android.security.keystore.KeyGenParameterSpec
import android.security.keystore.KeyPermanentlyInvalidatedException
import android.security.keystore.KeyProperties
import android.system.ErrnoException
import android.system.Os
import android.system.OsConstants
import java.io.File
import java.io.FileNotFoundException
import java.io.FileOutputStream
import java.io.IOException
import java.nio.ByteBuffer
import java.nio.ByteOrder
import java.security.GeneralSecurityException
import java.security.KeyStore
import java.security.ProviderException
import javax.crypto.AEADBadTagException
import javax.crypto.Cipher
import javax.crypto.KeyGenerator
import javax.crypto.SecretKey
import javax.crypto.spec.GCMParameterSpec

/**
 * The Android host's secret slot (docs/spec/sync/keys.yaml, Slot): each slot a file beside the store
 * at [store], its seed sealed with AES-GCM under one key the Android Keystore holds and never lets
 * leave it, the slot's name its additional data. A slot is written whole apart from it, synced, and
 * renamed into place, so it is absent or whole, and the copy a crash left apart is removed by the
 * slot's next read, fill or empty: one of any other length, which no fill leaves, is a
 * read that fails, refused `EMBEDDED_STORAGE` as a read the file system or the Keystore fails for any
 * reason but the file's absence is, its bytes left as they lie. A slot sealed under a Keystore key
 * this device does not hold (a backup restored to another device, the key invalidated) holds nothing
 * any key here opens, so it reads empty and is filled again. A slot that holds a seed this device can
 * read is never written again.
 */
internal class Slot(private val store: String, private val markers: File? = null) {
  /** docs/spec/sync/keys.yaml, Slot */
  fun device(name: String, count: Long): ByteArray? {
    val seed = read(name) ?: return null
    val marked = marked(name)
    if (marked != null && marked <= count) return seed
    seed.fill(0)
    try {
      empty(name)
    } catch (error: IOException) {
      throw Refused(STORAGE, error)
    }
    return null
  }

  /** docs/spec/storage/durability.md, Marker */
  fun mark(name: String, count: Long) {
    val file = marker(name) ?: return
    val apart = File("${file.path}.apart")
    FileOutputStream(apart).use { out ->
      out.write(ByteBuffer.allocate(4).order(ByteOrder.LITTLE_ENDIAN).putInt(count.toInt()).array())
      out.fd.sync()
    }
    Os.rename(apart.path, file.path)
    sync(file)
  }

  private fun marked(name: String): Long? {
    val file = marker(name) ?: return null
    val bytes = try {
      file.readBytes()
    } catch (error: FileNotFoundException) {
      if ((error.cause as? ErrnoException)?.errno == OsConstants.ENOENT) return null
      throw Refused(STORAGE, error)
    } catch (error: IOException) {
      throw Refused(STORAGE, error)
    }
    if (bytes.size != 4) throw Refused(STORAGE, null)
    return ByteBuffer.wrap(bytes).order(ByteOrder.LITTLE_ENDIAN).int.toLong() and 0xffffffffL
  }

  private fun marker(name: String): File? = markers?.let { File(it, "convex-embedded-marker-$name") }

  private fun sync(file: File) {
    val directory = Os.open(file.absoluteFile.parent, OsConstants.O_RDONLY, 0)
    try {
      Os.fsync(directory)
    } finally {
      Os.close(directory)
    }
  }

  /** What the slot [name] holds, null when it is empty. */
  fun read(name: String): ByteArray? {
    try {
      unfill(name)
    } catch (error: IOException) {
      throw Refused(STORAGE, error)
    }
    val sealed = try {
      file(name).readBytes()
    } catch (error: FileNotFoundException) {
      if ((error.cause as? ErrnoException)?.errno == OsConstants.ENOENT) return null
      throw Refused(STORAGE, error)
    } catch (error: IOException) {
      throw Refused(STORAGE, error)
    }
    if (sealed.size != WHOLE) throw Refused(STORAGE, null)
    val key = try {
      held()
    } catch (error: GeneralSecurityException) {
      throw Refused(STORAGE, error)
    } catch (error: IOException) {
      throw Refused(STORAGE, error)
    } catch (error: ProviderException) {
      throw Refused(STORAGE, error)
    } ?: return null
    return opened(sealed, name, key)
  }

  /** The seed [sealed] holds under [key], null when another key sealed it. */
  private fun opened(sealed: ByteArray, name: String, key: SecretKey): ByteArray? =
    try {
      val cipher = Cipher.getInstance(CIPHER)
      cipher.init(Cipher.DECRYPT_MODE, key, GCMParameterSpec(TAG, sealed, 0, NONCE))
      cipher.updateAAD(name.toByteArray())
      cipher.doFinal(sealed, NONCE, sealed.size - NONCE)
    } catch (_: AEADBadTagException) {
      null
    } catch (_: KeyPermanentlyInvalidatedException) {
      null
    } catch (error: GeneralSecurityException) {
      throw Refused(STORAGE, error)
    } catch (error: ProviderException) {
      throw Refused(STORAGE, error)
    }

  /** A read refused with its typed [code], none of which reads the slot empty. */
  class Refused(val code: String, cause: Exception?) : Exception("the slot could not be read", cause)

  /** Writes [secret] to the empty slot [name], synced to the disk before it returns. */
  fun fill(name: String, secret: ByteArray, count: Long? = null) {
    if (count != null) mark(name, count)
    val file = file(name)
    unfill(name)
    val held = held()
    if (held != null && file.length() == WHOLE.toLong()) {
      val standing = opened(file.readBytes(), name, held)
      if (standing != null) {
        standing.fill(0)
        throw IllegalStateException("the slot already holds a key")
      }
    }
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

  /** Removes the slot [name], synced to the disk before it returns; an absent slot is empty already. */
  fun empty(name: String) {
    marker(name)?.let { marker ->
      try {
        Os.remove(marker.path)
        sync(marker)
      } catch (error: ErrnoException) {
        if (error.errno != OsConstants.ENOENT) throw IOException("the slot's marker could not be removed", error)
      }
    }
    val file = file(name)
    val unfilled = unfill(name)
    try {
      Os.remove(file.path)
    } catch (error: ErrnoException) {
      if (error.errno != OsConstants.ENOENT) throw IOException("the slot could not be removed", error)
      if (!unfilled) return
    }
    val directory = Os.open(file.absoluteFile.parent, OsConstants.O_RDONLY, 0)
    try {
      Os.fsync(directory)
    } finally {
      Os.close(directory)
    }
  }

  /**
   * Removes every slot beside the store, its key's and each principal's, which a reset of the store
   * clears; a store with none is cleared.
   */
  fun clear() {
    val beside = File(store)
    val prefix = "${beside.name}-slot-"
    val files = beside.absoluteFile.parentFile?.listFiles { file -> file.name.startsWith(prefix) } ?: return
    for (file in files) if (!file.delete() && file.exists()) throw IOException("the slot could not be removed")
  }

  private fun file(name: String) = File("$store-slot-$name")

  /** Removes the copy of the slot [name] a crash left apart, answering whether there was one. */
  private fun unfill(name: String): Boolean =
    try {
      Os.remove("${file(name).path}.filling")
      true
    } catch (error: ErrnoException) {
      if (error.errno != OsConstants.ENOENT) throw IOException("the slot could not be removed", error)
      false
    }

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

  companion object {
    const val STORAGE = "EMBEDDED_STORAGE"
    private const val KEYSTORE = "AndroidKeyStore"
    private const val ALIAS = "dev.convex.embedded.slot"
    private const val CIPHER = "AES/GCM/NoPadding"
    private const val NONCE = 12
    private const val TAG = 128
    /** A whole slot: the nonce, the sealed 32-byte seed and the tag. */
    private const val WHOLE = NONCE + 32 + TAG / 8
  }
}
