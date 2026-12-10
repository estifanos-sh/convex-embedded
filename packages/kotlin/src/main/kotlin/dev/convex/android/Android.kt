package dev.convex.android

import android.content.ContentProvider
import android.content.ContentValues
import android.content.Context
import android.database.Cursor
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
