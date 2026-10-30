package dev.convex.embedded.notes

import android.graphics.Bitmap
import android.graphics.Canvas
import android.graphics.Color
import android.graphics.LinearGradient
import android.graphics.Paint
import android.graphics.Shader
import android.os.Debug
import android.os.SystemClock
import android.util.Log
import androidx.compose.foundation.text.input.placeCursorAtEnd
import androidx.compose.ui.graphics.asImageBitmap
import java.io.ByteArrayOutputStream
import androidx.compose.runtime.snapshotFlow
import kotlinx.coroutines.flow.first

/**
 * What a launch extra asks the app to do by itself, through the same models a person's taps
 * drive, so an emulator run measures and shows the app without a hand on it
 * (`adb shell am start -n dev.convex.embedded.notes/.NotesActivity -e drill <step>`):
 * `measure` opens notes, types, searches and logs the latencies [Perf] saw; `edit` opens the
 * second newest note and types into it; `search:<words>` searches; `revisions` takes a savepoint
 * and shows the revisions; `offline` types once the link drops; `seed:<n>` writes and opens a
 * note of `n` paragraphs; `image` stores a gradient image in the newest note; `open` opens the newest note; `type` types a sentence at the end of the
 * open note, one keystroke at a time; `held:<n>` opens each of the `n` newest notes cold and then
 * held, logging the process's memory as they are held, then once the link drops opens each again
 * offline.
 */
object Drill {
    suspend fun run(app: AppModel, step: String) {
        until { app.list.status != Pages.Status.LoadingFirstPage }
        when {
            step == "measure" -> measure(app)
            step == "edit" -> {
                until { app.connection.link == Connection.Link.Online }
                edit(app)
            }
            step == "revisions" -> {
                val first = app.list.results.firstOrNull() ?: return
                val note = app.open(first.id)
                until { note.loaded }
                note.savepoint()
                note.revisionsShown = true
            }
            step == "offline" -> offline(app)
            step.startsWith("seed:") -> seed(app, step.removePrefix("seed:").toInt())
            step == "type" -> type(app)
            step == "image" -> image(app)
            step == "open" -> {
                val first = app.list.results.firstOrNull() ?: return
                val note = app.open(first.id)
                until { note.loaded }
            }
            step.startsWith("search:") -> app.searchChanged(step.removePrefix("search:"))
            step.startsWith("held:") -> held(app, step.removePrefix("held:").toInt())
        }
    }

    private suspend fun held(app: AppModel, count: Int) {
        until { app.connection.link == Connection.Link.Online }
        while (app.list.results.size < count && app.list.status == Pages.Status.CanLoadMore) {
            app.list.loadMore()
            until { app.list.status != Pages.Status.LoadingMore }
        }
        val ids = app.list.results.take(count).map { it.id }
        memory(0)
        ids.forEachIndexed { index, id ->
            sample(app, id, "online", "cold")
            app.clearPath()
            if (index + 1 in listOf(1, 10, 40, 100)) memory(index + 1)
        }
        for (id in ids) {
            sample(app, id, "online", "held")
            app.clearPath()
        }
        Log.i(TAG, "held waiting offline")
        until { app.connection.link == Connection.Link.Offline }
        for (id in ids) {
            sample(app, id, "offline", "offline")
            app.clearPath()
        }
        memory(ids.size)
        Log.i(TAG, "held done")
    }

    /** Opens [id] and logs its span and class once its reads settle. */
    private suspend fun sample(app: AppModel, id: String, link: String, kind: String) {
        val started = SystemClock.elapsedRealtimeNanos()
        val note = app.open(id)
        until { note.loaded || note.unavailable != null }
        val ms = (SystemClock.elapsedRealtimeNanos() - started) / 1e6
        Log.i(TAG, "opens sample $link $kind $id ${"%.2f".format(ms)} ms ${note.unavailable ?: "loaded"}")
    }

    /**
     * Logs the process's resident bytes, the native heap's allocated bytes (the core's allocations
     * among them) and the live Java heap's, with [held] notes held: collected first, so the Java
     * figure is not whatever garbage the opens left.
     */
    private fun memory(held: Int) {
        val runtime = Runtime.getRuntime()
        runtime.gc()
        val resident = java.io.File("/proc/self/status").readLines()
            .firstOrNull { it.startsWith("VmRSS:") }?.filter(Char::isDigit)?.toLongOrNull()?.times(1024)
        Log.i(
            TAG,
            "held memory $held notes rss $resident B native ${Debug.getNativeHeapAllocatedSize()} B " +
                "java ${runtime.totalMemory() - runtime.freeMemory()} B",
        )
    }

    private suspend fun measure(app: AppModel) {
        while (app.list.results.size < 64 && app.list.status == Pages.Status.CanLoadMore) {
            app.list.loadMore()
            until { app.list.status != Pages.Status.LoadingMore }
        }
        for (document in app.list.results.take(40)) {
            val note = app.open(document.id)
            until { note.loaded || note.unavailable != null }
            app.clearPath()
        }
        val first = app.list.results.firstOrNull() ?: return
        val note = app.open(first.id)
        until { note.loaded || note.unavailable != null }
        for (character in if (note.loaded) " quick brown fox jumps over" else "") {
            note.type(note.title.draft + character)
            note.title.settle()
            until { app.list.results.firstOrNull()?.title == note.title.draft }
        }
        if (note.loaded) append(note, "Typed on the device, one keystroke at a time.")
        app.clearPath()
        for (words in listOf("roadmap", "budget", "meeting", "launch", "review", "notes", "plan", "draft")) {
            app.searchChanged(words)
            until { app.found?.let { it.status != Pages.Status.LoadingFirstPage || it.failure != null } ?: false }
            app.searchChanged("")
            until { app.found == null }
        }
        app.perf.report()
    }

    private suspend fun edit(app: AppModel) {
        val second = app.list.results.getOrNull(1) ?: return
        val note = app.open(second.id)
        until { note.loaded }
        for (character in " — edited on Android") note.type(note.title.draft + character)
        append(note, " Written on the device: every keystroke commits to the local store first.")
        note.settle()
    }

    /**
     * Keeps the newest note open, and once the link drops, types into it offline; the writes sync
     * when the link returns.
     */
    private suspend fun offline(app: AppModel) {
        val first = app.list.results.firstOrNull() ?: return
        val note = app.open(first.id)
        until { note.loaded }
        until { app.connection.link == Connection.Link.Offline }
        for (character in " (offline edit)") {
            note.type(note.title.draft + character)
            note.title.settle()
        }
        append(note, " Written with the deployment down.")
        note.settle()
    }

    /** A new note of [count] paragraphs, each placed after the one before it. */
    private suspend fun seed(app: AppModel, count: Int) {
        val id = app.client.mutation<Summary>("documents:write", mapOf("title" to "Blocks $count")).id
        var after: String? = null
        for (line in 0 until count) {
            after = app.client.mutation<String>(
                "blocks:insert",
                mapOf(
                    "documentId" to id,
                    "parent" to null,
                    "after" to after,
                    "type" to "paragraph",
                    "props" to mapOf("backgroundColor" to "default", "textColor" to "default", "textAlignment" to "left"),
                    "text" to "Line $line: the quick brown fox jumps over the lazy dog.",
                ),
            )
        }
        val note = app.open(id)
        until { note.loaded }
    }

    private suspend fun image(app: AppModel) {
        val first = app.list.results.firstOrNull() ?: return
        val note = app.open(first.id)
        until { note.loaded }
        val picture = Bitmap.createBitmap(1200, 800, Bitmap.Config.ARGB_8888)
        Canvas(picture).drawPaint(
            Paint().apply { shader = LinearGradient(0f, 0f, 1200f, 800f, Color.CYAN, Color.BLUE, Shader.TileMode.CLAMP) },
        )
        val bytes = ByteArrayOutputStream().also { picture.compress(Bitmap.CompressFormat.JPEG, 85, it) }.toByteArray()
        note.body.image(bytes, picture.asImageBitmap(), "Drill", "image/jpeg")
    }

    private suspend fun type(app: AppModel) {
        val note = app.path.lastOrNull()?.let(app::note) ?: return
        until { note.loaded }
        append(note, " typed on the device, one keystroke at a time")
        app.perf.report()
    }

    /** Types [text] at the end of the note's last block of text, a keystroke at a time, each written before the next. */
    private suspend fun append(note: NoteModel, text: String) {
        val body = note.body
        val block = body.entries.asReversed().firstNotNullOfOrNull { entry -> body.block(entry.id)?.takeIf { it.text } } ?: return
        for (character in text) {
            block.field.edit {
                append(character.toString())
                placeCursorAtEnd()
            }
            block.type(block.field.text.toString())
            block.title.settle()
        }
    }

    /** Returns once [condition] holds, rechecked each time a state it read changes. */
    private suspend fun until(condition: () -> Boolean) {
        snapshotFlow(condition).first { it }
    }

    private const val TAG = "perf"
}
