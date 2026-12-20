package sh.estifanos.convex.embedded.platform

import android.content.Context
import com.google.android.gms.auth.blockstore.Blockstore
import com.google.android.gms.auth.blockstore.DeleteBytesRequest
import com.google.android.gms.auth.blockstore.RetrieveBytesRequest
import com.google.android.gms.auth.blockstore.StoreBytesData
import com.google.android.gms.tasks.Tasks

/// docs/spec/runtime/kotlin.yaml, Recovered
internal class Synced(context: Context, private val local: Slot) {
  private val client = Blockstore.getClient(context)

  private fun encrypted(): Boolean = Tasks.await(client.isEndToEndEncryptionAvailable())

  /// docs/spec/runtime/kotlin.yaml, Recovered
  fun read(name: String): ByteArray? {
    if (!encrypted()) return local.read(name)
    val request = RetrieveBytesRequest.Builder().setKeys(listOf(name)).build()
    return Tasks.await(client.retrieveBytes(request)).blockstoreDataMap[name]?.bytes
  }

  /// docs/spec/runtime/kotlin.yaml, Recovered
  fun fill(name: String, secret: ByteArray) {
    if (!encrypted()) return local.fill(name, secret)
    read(name)?.let { held ->
      held.fill(0)
      throw IllegalStateException("the slot already holds a key")
    }
    val data = StoreBytesData.Builder().setKey(name).setBytes(secret).setShouldBackupToCloud(true).build()
    Tasks.await(client.storeBytes(data))
  }

  /// docs/spec/runtime/kotlin.yaml, Recovered
  fun empty(name: String) {
    if (!encrypted()) return local.empty(name)
    Tasks.await(client.deleteBytes(DeleteBytesRequest.Builder().setKeys(listOf(name)).build()))
  }
}
