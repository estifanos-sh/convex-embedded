package dev.convex.embedded.notes

import android.content.Intent
import android.os.Bundle
import android.os.SystemClock
import androidx.activity.ComponentActivity
import androidx.activity.enableEdgeToEdge
import androidx.activity.compose.setContent
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateListOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.lifecycle.lifecycleScope
import dev.convex.android.ConvexClient
import dev.convex.android.Float64
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.MainScope
import kotlinx.coroutines.plus
import kotlinx.coroutines.launch
import kotlinx.serialization.Serializable
import kotlinx.serialization.json.JsonElement

class NotesActivity : ComponentActivity() {
    override fun onCreate(savedInstanceState: Bundle?) {
        enableEdgeToEdge()
        super.onCreate(savedInstanceState)
        setContent { NotesScreen(app) }
        drill(intent)
    }

    override fun onNewIntent(intent: Intent) {
        super.onNewIntent(intent)
        drill(intent)
    }

    private val app: AppModel
        get() = (application as NotesApplication).app

    private fun drill(intent: Intent) {
        intent.getStringExtra("drill")?.let { step -> lifecycleScope.launch { Drill.run(app, step) } }
    }
}

/** The process's one client and model: an activity recreated on rotation finds them as they were. */
class NotesApplication : android.app.Application() {
    val app by lazy { AppModel(ConvexClient(BuildConfig.DEPLOYMENT_URL), deployed = BuildConfig.DEPLOYMENT_URL.isNotEmpty()) }
}

/** The app's one composition root: the client, the list and search, and each opened note. */
class AppModel(val client: ConvexClient, deployed: Boolean) {
    val scope: CoroutineScope = MainScope() + Dispatchers.Main.immediate
    val connection = Connection(scope, client, deployed)
    val perf = Perf()
    val path = mutableStateListOf<String>()
    var search by mutableStateOf("")
        private set
    var failure by mutableStateOf<String?>(null)
    var creating by mutableStateOf(false)
        private set
    val list = client.pages<Summary>(scope, "documents:list", numItems = PAGE_SIZE) { it.id }

    /** The search whose answer the list shows; a newer search replaces it once its first page lands. */
    var found by mutableStateOf<Pages<Summary>?>(null)
        private set
    private var searching: Pages<Summary>? = null
    val pinned = client.live<List<Summary>>(scope, "local/pins:pinned")

    /**
     * The note a tap is opening: its reads run while the list stays, and the navigation waits
     * until they settle, so the note renders once, its first page whole (Principle 4).
     */
    var opening by mutableStateOf<NoteModel?>(null)
        private set

    /** The write whose row the list has yet to show, and when it began. */
    private var awaited: Triple<String, String, Long>? = null
    private val notes = mutableMapOf<String, NoteModel>()
    private var listed = false

    init {
        list.changed = { listChanged() }
        connection.opened = {
            if (perf.last(Perf.Kind.Online) == null) perf.record(Perf.Kind.Online, perf.launched)
            reopen()
        }
    }

    /** Holds every failed query again, as the link that may have made it fail comes back. */
    fun reopen() {
        list.reopen()
        found?.reopen()
        searching?.reopen()
        pinned.reopen()
        opening?.reopen()
        notes.values.forEach { it.reopen() }
    }

    /** The rows the list shows: what the search found, else the pinned documents then the rest. */
    val rows: List<Summary>
        get() {
            found?.let { return it.results }
            val pins = pinned.value.orEmpty()
            if (pins.isEmpty()) return list.results
            val ids = pins.map { it.id }.toSet()
            return pins + list.results.filter { it.id !in ids }
        }

    val pinnedIds: Set<String>
        get() = pinned.value.orEmpty().map { it.id }.toSet()

    /** The note [id] names, opened once and held for the rest of the session. */
    fun note(id: String): NoteModel = notes.getOrPut(id) { NoteModel(id, this) }

    /**
     * Opens the note [id] names: its reads start now, as the tap that asked for it lands, and it
     * goes on the stack once they have settled, over the stack or, with [replace], in its place.
     * A note already held goes on at once.
     */
    fun open(id: String, replace: Boolean = false): NoteModel {
        notes[id]?.let { held ->
            cancel()
            push(id, replace)
            return held
        }
        opening?.takeIf { it.id == id }?.let { return it }
        cancel()
        val opened = NoteModel(id, this)
        opening = opened
        opened.settled = {
            if (opening === opened) {
                opening = null
                notes[id] = opened
                push(id, replace)
            }
        }
        opened.update()
        return opened
    }

    /** A tap on a row: opens its note, or, on the row already opening, cancels that. */
    fun tap(id: String, replace: Boolean) {
        if (opening?.id == id) cancel() else open(id, replace)
    }

    /** Lets go of the note a tap is opening, before it reached the stack. */
    fun cancel() {
        val note = opening ?: return
        opening = null
        scope.launch { note.close() }
    }

    private fun push(id: String, replace: Boolean) {
        if (replace) path.clear()
        path.add(id)
        if (replace) pathChanged()
    }

    /** Leaves the note on top of the stack; it stays held, so it opens again at once and offline. */
    fun back() {
        path.removeLastOrNull()
        pathChanged()
    }

    fun clearPath() {
        path.clear()
        pathChanged()
    }

    /** Lets go of the notes off the stack whose row is gone; every other note stays held. */
    private fun pathChanged() {
        for (id in notes.filterValues { it.read.value?.isEmpty() == true }.keys) vanished(id)
    }

    /** A held note's row is gone: lets go of its reads once it is off the stack. */
    fun vanished(id: String) {
        if (id in path) return
        val note = notes.remove(id) ?: return
        scope.launch { note.close() }
    }

    fun searchChanged(next: String) {
        search = next
        searching?.close()
        searching = null
        val query = next.trim()
        if (query.isEmpty()) {
            found?.close()
            found = null
            return
        }
        val started = SystemClock.elapsedRealtimeNanos()
        val pages = client.pages<Summary>(scope, "documents:search", mapOf("query" to query), PAGE_SIZE) { it.id }
        searching = pages
        pages.changed = changed@{
            if (pages !== searching || (pages.status == Pages.Status.LoadingFirstPage && pages.failure == null)) return@changed
            searching = null
            found?.close()
            found = pages
            perf.record(Perf.Kind.Search, started)
        }
    }

    suspend fun create() {
        if (creating) return
        creating = true
        failure = null
        try {
            open(client.mutation<Summary>("documents:write", emptyMap()).id)
        } catch (error: CancellationException) {
            throw error
        } catch (error: Exception) {
            failure = describe(error)
        } finally {
            creating = false
        }
    }

    suspend fun delete(id: String) {
        failure = null
        if (opening?.id == id) cancel()
        notes.remove(id)?.let { note ->
            path.removeAll { it == id }
            note.close()
        }
        try {
            client.mutation("documents:del", mapOf("id" to id))
        } catch (error: CancellationException) {
            throw error
        } catch (error: Exception) {
            failure = describe(error)
        }
    }

    suspend fun togglePin(id: String) {
        try {
            client.mutation<Boolean>("local/pins:toggle", mapOf("documentId" to id))
        } catch (error: CancellationException) {
            throw error
        } catch (error: Exception) {
            failure = describe(error)
        }
    }

    /** A title write began: the list's next answer that shows it times the write's way to the list. */
    fun titleWritten(id: String, title: String) {
        awaited = Triple(id, title, SystemClock.elapsedRealtimeNanos())
    }

    private fun listChanged() {
        if (!listed && list.status != Pages.Status.LoadingFirstPage) {
            listed = true
            perf.record(Perf.Kind.List, perf.launched)
        }
        val (id, title, since) = awaited ?: return
        if (list.results.none { it.id == id && it.title == title }) return
        awaited = null
        perf.record(Perf.Kind.Update, since)
    }

    companion object {
        const val PAGE_SIZE = 32.0
    }
}

/** One opened note: its row, title, body, likes and tags, review status, and revisions. */
class NoteModel(val id: String, private val app: AppModel) {
    @Serializable
    data class Meta(val likes: Float64, val tags: List<String>)

    @Serializable
    data class Review(val status: String, val reviewer: String? = null)

    @Serializable
    data class Revision(
        val revId: String,
        val origin: String,
        val status: String,
        val createdAt: Float64,
        val deleted: Boolean,
        val value: JsonElement? = null,
        val code: String? = null,
        val data: JsonElement? = null,
    )

    private val client = app.client
    private val scope = app.scope
    private val opened = SystemClock.elapsedRealtimeNanos()
    private var timed = false

    /** Told once, when the reads first settle: the note loaded, or why it cannot be shown. */
    var settled: (() -> Unit)? = null
    val read = client.live<List<Summary>>(scope, "documents:read", mapOf("id" to id))
    val title = Title(scope) { base, next ->
        client.mutation("documents:editTitle", buildMap {
            put("id", id)
            put("next", next)
            if (base != null) put("base", base)
        })
    }
    val body = Body(scope, client, id)
    val meta = client.live<Meta?>(scope, "meta:get", mapOf("id" to id))
    val review = client.live<Review?>(scope, "review:get", mapOf("id" to id))
    var revisions by mutableStateOf<Live<PageResult<Revision>>?>(null)
        private set
    var revisionsShown by mutableStateOf(false)
    var failure by mutableStateOf<String?>(null)

    init {
        title.committed = { app.perf.record(Perf.Kind.Keystroke, it) }
        body.committed = {
            app.perf.record(Perf.Kind.Keystroke, it)
            update()
        }
        body.changed = { update() }
        read.changed = {
            read.value?.firstOrNull()?.let { row -> title.read(row.title) }
            if (read.value?.isEmpty() == true) app.vanished(id)
            update()
        }
    }

    /** Whether the note is there to edit: its row and the first page of its body read. */
    val loaded: Boolean
        get() = read.value?.isNotEmpty() == true && body.loaded

    val whole: Boolean
        get() = loaded && body.whole

    /** Why the note cannot be shown, once its reads say so. */
    val unavailable: String?
        get() = read.failure ?: body.readFailure
            ?: if (read.value?.isEmpty() == true) "This document is no longer available." else null

    val saving: Boolean
        get() = title.saving || body.saving

    val saveFailure: String?
        get() = title.failure ?: body.failure

    fun type(next: String) {
        title.type(next)
        app.titleWritten(id, next)
    }

    suspend fun like() = run("meta:updateLikes", mapOf("id" to id, "delta" to 1.0))

    suspend fun tag(tag: String, present: Boolean) =
        run("meta:updateTags", mapOf("id" to id, "tag" to tag, "present" to present))

    fun openRevisions() {
        revisions = client.live<PageResult<Revision>>(
            scope,
            "rev:list",
            mapOf("id" to id, "paginationOpts" to mapOf("numItems" to 64.0, "cursor" to null)),
        )
    }

    fun closeRevisions() {
        revisions?.close()
        revisions = null
    }

    suspend fun savepoint() {
        settle()
        call<Revision?>("rev:create", mapOf("id" to id))
    }

    suspend fun restore(revId: String) {
        settle()
        call<Revision?>("rev:restore", mapOf("id" to id, "revId" to revId))
    }

    suspend fun settle() {
        title.settle()
        body.settle()
    }

    fun reopen() {
        read.reopen()
        body.reopen()
        meta.reopen()
        review.reopen()
        revisions?.reopen()
    }

    suspend fun close() {
        settle()
        read.close()
        body.close()
        meta.close()
        review.close()
        closeRevisions()
    }

    fun update() {
        val shown = loaded
        if (shown || unavailable != null) {
            settled?.let {
                settled = null
                it()
            }
        }
        if (timed || !shown) return
        timed = true
        app.perf.record(Perf.Kind.Open, opened)
    }

    private suspend fun run(name: String, args: Map<String, Any?>) {
        try {
            failure = null
            client.mutation(name, args)
        } catch (error: CancellationException) {
            throw error
        } catch (error: Exception) {
            failure = describe(error)
        }
    }

    private suspend inline fun <reified T> call(name: String, args: Map<String, Any?>): T? =
        try {
            failure = null
            client.mutation<T>(name, args)
        } catch (error: CancellationException) {
            throw error
        } catch (error: Exception) {
            failure = describe(error)
            null
        }
}
