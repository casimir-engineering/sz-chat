package org.telegram.friends

import android.content.Context
import java.io.File

/** Builds an update from the installed app and what changed. `cpp/update.c`. */
internal object UpdateDelta {
    private external fun rebuild(old: String, changes: String, next: String, size: Long): Boolean

    /** The difference that fits the installed app exactly, if there is one. */
    fun of(context: Context, release: Release): Delta? {
        val delta = release.deltas.firstOrNull { it.from == BuildConfig.VERSION_CODE } ?: return null
        return delta.takeIf { runCatching { sha256(File(context.applicationInfo.sourceDir)) }.getOrNull() == it.base }
    }

    /** [next] is not checked here: that is for [Release.verify], as with a package that came whole. */
    fun rebuild(context: Context, delta: Delta, changes: File, next: File, size: Long) {
        if (sha256(changes) != delta.sha256) throw UntrustedUpdate()
        System.loadLibrary("szupdate")
        if (!rebuild(context.applicationInfo.sourceDir, changes.path, next.path, size)) throw UntrustedUpdate()
    }
}
