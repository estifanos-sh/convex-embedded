package sh.estifanos.convex.embedded.platform

import android.content.Context
import android.net.ConnectivityManager
import android.net.Network

/// docs/spec/runtime/kotlin.yaml, Reachable
internal class NetworkMonitor(context: Context, private val changed: (Boolean) -> Unit) {
    private val manager = context.getSystemService(ConnectivityManager::class.java)
    private sealed interface Reach {
        data object Offline : Reach

        class Online(val network: Network) : Reach
    }

    private val callback = object : ConnectivityManager.NetworkCallback() {
        private var reach: Reach = Reach.Offline

        @Synchronized
        override fun onAvailable(network: Network) {
            reach = Reach.Online(network)
            changed(true)
        }

        // docs/spec/runtime/kotlin.yaml, Reachable
        @Synchronized
        override fun onLost(network: Network) {
            if ((reach as? Reach.Online)?.network != network) return
            reach = Reach.Offline
            changed(false)
        }
    }

    // docs/spec/runtime/kotlin.yaml, Reachable
    fun start() = synchronized(callback) {
        manager.registerDefaultNetworkCallback(callback)
        if (manager.activeNetwork == null) changed(false)
    }

    fun stop() = manager.unregisterNetworkCallback(callback)
}
