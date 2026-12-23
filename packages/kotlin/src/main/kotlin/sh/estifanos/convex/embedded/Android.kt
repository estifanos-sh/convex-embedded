package sh.estifanos.convex.embedded

import android.content.ContentProvider
import android.content.ContentValues
import android.content.Context
import android.database.Cursor
import android.net.Uri
import java.util.concurrent.atomic.AtomicReference

/// docs/spec/runtime/kotlin.yaml, Store
internal object EmbeddedContext {
    private val held = AtomicReference<Context>()

    val application: Context
        get() = checkNotNull(held.get()) { "the library's context provider has not run" }

    val applicationOrNull: Context?
        get() = held.get()

    fun hold(application: Context) {
        held.compareAndSet(null, application)
    }
}

/// docs/spec/runtime/kotlin.yaml, Store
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
