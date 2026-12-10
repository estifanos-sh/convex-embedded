package dev.convex.embedded.platform

import android.content.Context
import com.google.android.gms.auth.blockstore.Blockstore
import com.google.android.gms.auth.blockstore.DeleteBytesRequest
import com.google.android.gms.auth.blockstore.RetrieveBytesRequest
import com.google.android.gms.auth.blockstore.StoreBytesData
import com.google.android.gms.tasks.Tasks

/**
 * The `recovery` slot (docs/spec/sync/keys.yaml, Slot, Recovery): kept in Google's Block Store with
 * cloud backup, which carries it end to end encrypted to the user's new device, only while Block
 * Store answers that end-to-end encryption is available, and in [local], this device's own slot,
 * otherwise. Each call blocks its caller on Block Store's answer, so it runs off the core's thread.
 * A slot that holds a code is never written again, as [local]'s is not.
 */
internal class Synced(context: Context, private val local: Slot) {
  private val client = Blockstore.getClient(context)

  private fun encrypted(): Boolean = Tasks.await(client.isEndToEndEncryptionAvailable())

  /** What the slot [name] holds, null when it is empty. */
  fun read(name: String): ByteArray? {
    if (!encrypted()) return local.read(name)
    val request = RetrieveBytesRequest.Builder().setKeys(listOf(name)).build()
    return Tasks.await(client.retrieveBytes(request)).blockstoreDataMap[name]?.bytes
  }

  /** Writes [secret] to the empty slot [name]. */
  fun fill(name: String, secret: ByteArray) {
    if (!encrypted()) return local.fill(name, secret)
    read(name)?.let { held ->
      held.fill(0)
      throw IllegalStateException("the slot already holds a key")
    }
    val data = StoreBytesData.Builder().setKey(name).setBytes(secret).setShouldBackupToCloud(true).build()
    Tasks.await(client.storeBytes(data))
  }

  /** Removes the slot [name]; an absent slot is empty already. */
  fun empty(name: String) {
    if (!encrypted()) return local.empty(name)
    Tasks.await(client.deleteBytes(DeleteBytesRequest.Builder().setKeys(listOf(name)).build()))
  }
}
