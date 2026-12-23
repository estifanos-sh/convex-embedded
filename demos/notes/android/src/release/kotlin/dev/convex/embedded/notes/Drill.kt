package dev.convex.embedded.notes

import android.content.Context
import android.content.Intent

/** A shipped build runs no drill: the `drill` launch extra does nothing (the bench build's runs it). */
object Drill {
    @Suppress("UNUSED_PARAMETER")
    fun open(app: NotesViewModel, activity: Context, intent: Intent) = Unit
}
