package dev.convex.android

import android.content.ContentProvider
import android.content.ContentValues
import android.content.Context
import android.database.Cursor
import android.net.ConnectivityManager
import android.net.Network
import android.net.Uri
import java.util.concurrent.atomic.AtomicReference

/**
 * The application's context, which the library's manifest has the system hand it at process
 * start (as Firebase's does), so a client made with no [EmbeddedStore] finds its files.
 */
internal object EmbeddedContext {
    private val held = AtomicReference<Context>()

    val application: Context
        get() = checkNotNull(held.get()) { "the library's context provider has not run" }

    fun hold(application: Context) {
        held.compareAndSet(null, application)
    }
}

/** Hands [EmbeddedContext] the application's context; the library's manifest declares it, and an app never calls it. */
class EmbeddedContextProvider : ContentProvider() {
    override fun onCreate(): Boolean {
        EmbeddedContext.hold(requireNotNull(context).applicationContext)
        return true
    }

    override fun query(
        uri: Uri,
        projection: Array<out String>?,
        selection: String?,
        selectionArgs: Array<out String>?,
        sortOrder: String?,
    ): Cursor? = null

    override fun getType(uri: Uri): String? = null

    override fun insert(uri: Uri, values: ContentValues?): Uri? = null

    override fun delete(uri: Uri, selection: String?, selectionArgs: Array<out String>?): Int = 0

    override fun update(
        uri: Uri,
        values: ContentValues?,
        selection: String?,
        selectionArgs: Array<out String>?,
    ): Int = 0
}

/** The platform's reachability events: the one the core's `network` input and the reconnect clock follow. */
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

        // Switching networks reports the new default available before the old one lost.
        @Synchronized
        override fun onLost(network: Network) {
            if ((reach as? Reach.Online)?.network != network) return
            reach = Reach.Offline
            changed(false)
        }
    }

    // Registering reports nothing while no network exists: the first report is read under the callback's lock.
    fun start() = synchronized(callback) {
        manager.registerDefaultNetworkCallback(callback)
        if (manager.activeNetwork == null) changed(false)
    }

    fun stop() = manager.unregisterNetworkCallback(callback)
}
