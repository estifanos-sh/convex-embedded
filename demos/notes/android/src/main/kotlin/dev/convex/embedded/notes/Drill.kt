package dev.convex.embedded.notes

import androidx.compose.runtime.snapshotFlow
import kotlinx.coroutines.flow.first

/**
 * What a launch extra asks the app to do by itself, through the same models a person's taps
 * drive, so an emulator run measures and shows the app without a hand on it
 * (`adb shell am start -n dev.convex.embedded.notes/.NotesActivity -e drill <step>`):
 * `measure` opens notes, types, searches and logs the latencies [Perf] saw; `edit` opens the
 * second newest note and types into it; `search:<words>` searches; `revisions` takes a savepoint
 * and shows the revisions; `offline` types once the link drops.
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
            step.startsWith("search:") -> app.searchChanged(step.removePrefix("search:"))
        }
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
        for (character in if (note.loaded) "Typed on the device, one keystroke at a time." else "") {
            note.body.edit(note.body.text + character)
            note.body.settle()
        }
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
        note.body.edit(note.body.text + "\nWritten on the device: every keystroke commits to the local store first.")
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
        note.body.edit(note.body.text + "\nWritten with the deployment down.")
        note.settle()
    }

    /** Returns once [condition] holds, rechecked each time a state it read changes. */
    private suspend fun until(condition: () -> Boolean) {
        snapshotFlow(condition).first { it }
    }
}
