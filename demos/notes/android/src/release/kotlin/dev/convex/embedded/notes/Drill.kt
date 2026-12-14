package dev.convex.embedded.notes

import android.content.Context

/** A shipped build runs no drill: the `drill` launch extra does nothing (the bench build's runs it). */
object Drill {
    @Suppress("UNUSED_PARAMETER")
    suspend fun run(app: NotesViewModel, activity: Context, steps: String) = Unit
}
