package dev.convex.embedded.notes

import android.graphics.Bitmap
import android.graphics.Canvas
import android.graphics.Color
import android.graphics.LinearGradient
import android.graphics.Paint
import android.graphics.Shader
import android.os.SystemClock
import android.util.Log
import androidx.compose.foundation.text.input.placeCursorAtEnd
import androidx.compose.runtime.snapshotFlow
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.text.TextRange
import java.io.ByteArrayOutputStream
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.flow.first

/**
 * What a launch extra asks the app to do by itself, through the same models a person's taps
 * drive, so an emulator run shows and measures the app with no hand on it and no UI reaching it
 * (`adb shell am start -n dev.convex.embedded.notes/.NotesActivity -e drill <steps>`). Steps are
 * separated by `;`:
 *
 * - `signin:<name>` signs in;
 * - `seed` writes the fixed workspace of the workspace design’s §8.10 through the app's own
 *   functions: a shared space with a tree three deep, a page with every block kind, a savepoint,
 *   a trashed page, and a private space;
 * - `open:<title>` opens the page of that title; `home` closes every screen;
 * - `slash`, `format`, `share`, `history`, `comments` show those on the open page; `trash`,
 *   `settings`, `locked` and `search:<words>` those screens;
 * - `theme:dark|light|system` pins the theme for a screenshot; `state` logs what the reads hold;
 * - `type` types a sentence at the end of the open page, a keystroke at a time, and logs its span.
 */
object Drill {
    suspend fun run(app: AppModel, steps: String) {
        for (step in steps.split(';').map { it.trim() }.filter { it.isNotEmpty() }) {
            try {
                step(app, step)
                Log.i(TAG, "drill $step done")
            } catch (error: CancellationException) {
                throw error
            } catch (error: Exception) {
                Log.i(TAG, "drill $step failed: ${describe(error)}")
            }
        }
    }

    private suspend fun step(app: AppModel, step: String) {
        val (verb, rest) = step.split(':', limit = 2).let { it[0] to it.getOrNull(1).orEmpty() }
        if (verb == "signin") return app.signIn(rest)
        if (verb == "theme") {
            app.dark = when (rest) {
                "dark" -> true
                "light" -> false
                else -> null
            }
            return
        }
        until { app.workspace != null }
        val workspace = app.workspace ?: return
        if (verb == "state") {
            Log.i(
                TAG,
                "drill state link ${app.connection.link} spaces ${workspace.spaces.status} ${workspace.spaces.failure} " +
                    "pins ${workspace.pins.status} ${workspace.pins.failure} recent ${workspace.recent.status} " +
                    "keys ${workspace.keys.state::class.simpleName} ${workspace.keys.failure} devices ${workspace.devices.failure}",
            )
            return
        }
        when (verb) {
            "seed" -> seed(workspace)
            "home" -> while (workspace.stack.isNotEmpty()) workspace.back()
            "open" -> open(workspace, rest)
            "slash" -> page(workspace)?.let { page ->
                val block = page.body.entries.firstNotNullOfOrNull { entry -> page.body.block(entry.id)?.takeIf { it.text && it.type == "paragraph" } } ?: return
                page.body.focus = Body.Focus(block.id, TextRange(block.field.text.length))
                until { page.body.focused == block.id }
                page.body.slash = Body.Slash(block.id, block.field.text.length, "")
            }
            "format" -> page(workspace)?.let { page ->
                val block = page.body.entries.firstNotNullOfOrNull { entry -> page.body.block(entry.id)?.takeIf { it.text && it.field.text.length > 12 } } ?: return
                page.body.focus = Body.Focus(block.id, TextRange(0, 9))
            }
            "share" -> page(workspace)?.sharing = true
            "history" -> page(workspace)?.let { page ->
                page.panel = PageModel.Panel.History
                until { page.revisions.value != null }
                page.preview = page.revisions.value?.page?.filter { it.status == "retained" }?.maxByOrNull { if (it.origin == "rejected") Double.MAX_VALUE else it.createdAt }
            }
            "comments" -> page(workspace)?.openComments()
            "search" -> {
                workspace.go(Route.Search)
                workspace.search?.type(rest)
            }
            "trash" -> workspace.go(Route.Trash, replace = true)
            "settings" -> workspace.go(Route.Settings, replace = true)
            "locked" -> workspace.go(Route.Locked, replace = true)
            "type" -> type(workspace)
        }
    }

    private fun page(workspace: Workspace): PageModel? =
        (workspace.route as? Route.Page)?.let { workspace.page(it.id, it.space) }

    /** Opens the first page titled [title] across the spaces, once its space's pages are read. */
    private suspend fun open(workspace: Workspace, title: String) {
        until { workspace.spaces.status != Pages.Status.LoadingFirstPage }
        for (entry in workspace.spaces.results) {
            val space = workspace.space(entry.space.id)
            until { space.pages.status == Pages.Status.Exhausted || space.pages.failure != null }
            val found = space.pages.results.firstOrNull { it.name == title && it.trashedAt == null } ?: continue
            workspace.go(Route.Page(found.id, entry.space.id), replace = true)
            val page = workspace.page(found.id, entry.space.id)
            until { page.loaded || page.sealed || page.forged || page.unavailable != null }
            return
        }
    }

    /**
     * The §8.10 workspace: "Team" shared, with Roadmap › Q1 › Launch plan, a page with every
     * block kind, a savepoint and a trashed page; "Journal" private.
     */
    private suspend fun seed(workspace: Workspace) {
        until { workspace.spaces.status != Pages.Status.LoadingFirstPage }
        val client = workspace.client
        val team = client.mutation<Space>("spaces:create", mapOf("kind" to "shared", "title" to "Team"))
        val roadmap = page(workspace, team.space, null, null, "Roadmap", "🧭")
        val q1 = page(workspace, team.space, roadmap, null, "Q1", "📈")
        page(workspace, team.space, q1, null, "Launch plan", "🚀")
        val every = page(workspace, team.space, null, roadmap, "Every block", "📄")
        val ideas = page(workspace, team.space, null, every, "Ideas", "💡")
        val scratch = page(workspace, team.space, null, ideas, "Scratch", null)
        var after: String? = null
        for ((type, props, text) in BLOCKS) {
            val id = client.mutation<String>(
                "blocks:insert",
                mapOf("space" to team.space, "page" to every, "parent" to null, "after" to after, "type" to type, "props" to Body.defaults(type) + props, "text" to text),
            )
            after = id
            if (text.startsWith("Pages work")) {
                client.mutation<Unit?>(
                    "blocks:edit",
                    mapOf(
                        "id" to id,
                        "content" to mapOf(
                            "text" to text,
                            "marks" to listOf(
                                mapOf("from" to 0.0, "to" to 10.0, "key" to "bold", "value" to true),
                                mapOf("from" to 11.0, "to" to 23.0, "key" to "italic", "value" to true),
                                mapOf("from" to 28.0, "to" to 33.0, "key" to "code", "value" to true),
                            ),
                        ),
                    ),
                )
            }
        }
        client.mutation<Unit?>("pages:tag", mapOf("id" to every, "tag" to "design", "present" to true))
        client.mutation<Unit?>("pages:tag", mapOf("id" to every, "tag" to "draft", "present" to true))
        client.mutation<Unit?>("rev:create", mapOf("id" to every))
        client.mutation<Unit?>("pages:trash", mapOf("id" to scratch))
        client.mutation<Boolean>("local/pins:toggle", mapOf("page" to every))
        client.mutation<Boolean>("local/pins:toggle", mapOf("page" to roadmap))
        client.mutation<Unit?>("comments:create", mapOf("space" to team.space, "page" to every, "body" to "Every kind of block, in one page."))
        workspace.go(Route.Page(every, team.space), replace = true)
        val page = workspace.page(every, team.space)
        until { page.loaded }
        image(page)
        workspace.createSpace(private = true, title = "Journal")
    }

    @kotlinx.serialization.Serializable
    private data class Space(val space: String, val home: String)

    private suspend fun page(workspace: Workspace, space: String, parent: String?, after: String?, title: String, icon: String?): String =
        workspace.client.mutation<String>(
            "pages:create",
            mapOf("space" to space, "parent" to parent, "after" to after, "title" to title) + (icon?.let { mapOf("icon" to it) } ?: emptyMap()),
        )

    /** Stores a gradient image at the end of [page]. */
    private fun image(page: PageModel) {
        val picture = Bitmap.createBitmap(1200, 700, Bitmap.Config.ARGB_8888)
        Canvas(picture).drawPaint(
            Paint().apply { shader = LinearGradient(0f, 0f, 1200f, 700f, Color.rgb(255, 214, 165), Color.rgb(120, 150, 255), Shader.TileMode.CLAMP) },
        )
        val bytes = ByteArrayOutputStream().also { picture.compress(Bitmap.CompressFormat.JPEG, 85, it) }.toByteArray()
        page.body.image(bytes, picture.asImageBitmap(), "Gradient.jpg", "image/jpeg")
    }

    /** Types a sentence at the end of the open page's last block of text, a keystroke at a time, each written before the next. */
    private suspend fun type(workspace: Workspace) {
        val page = page(workspace) ?: return
        until { page.loaded }
        val body = page.body
        val block = body.entries.asReversed().firstNotNullOfOrNull { entry -> body.block(entry.id)?.takeIf { it.text } } ?: return
        val started = SystemClock.elapsedRealtimeNanos()
        val text = " typed on the device, one keystroke at a time"
        for (character in text) {
            block.field.edit {
                append(character.toString())
                placeCursorAtEnd()
            }
            block.type(block.field.text.toString())
            block.title.settle()
        }
        val ms = (SystemClock.elapsedRealtimeNanos() - started) / 1e6
        Log.i(TAG, "drill type ${text.length} keystrokes ${"%.1f".format(ms)} ms")
    }

    /** Returns once [condition] holds, rechecked each time a state it read changes. */
    private suspend fun until(condition: () -> Boolean) {
        snapshotFlow(condition).first { it }
    }

    private val BLOCKS: List<Triple<String, Map<String, Any?>, String>> = listOf(
        Triple("heading", mapOf("level" to 1.0), "Every block"),
        Triple("paragraph", emptyMap(), "Pages work offline and merge when they sync, every keystroke on this device first."),
        Triple("heading", mapOf("level" to 2.0), "Lists"),
        Triple("bulletListItem", emptyMap(), "A bulleted item"),
        Triple("bulletListItem", emptyMap(), "Another, written offline"),
        Triple("numberedListItem", emptyMap(), "First step"),
        Triple("numberedListItem", emptyMap(), "Second step"),
        Triple("checkListItem", mapOf("checked" to true), "Sketch the sidebar"),
        Triple("checkListItem", emptyMap(), "Ship the private spaces"),
        Triple("toggleListItem", emptyMap(), "A toggle with more inside"),
        Triple("heading", mapOf("level" to 3.0), "Quotes and callouts"),
        Triple("quote", emptyMap(), "The deployment is a peer, not the only truth."),
        Triple("callout", emptyMap(), "Private spaces are end-to-end encrypted."),
        Triple("codeBlock", mapOf("language" to "kotlin"), "val page = workspace.page(id, space)"),
        Triple("divider", emptyMap(), ""),
        Triple("paragraph", emptyMap(), "An image follows."),
    )

    private const val TAG = "perf"
}
