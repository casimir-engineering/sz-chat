package org.telegram.friends

import android.graphics.Color.parseColor
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.unit.Dp
import app.shenzhen.friends.plugin.FriendsHost
import org.json.JSONObject
import java.io.File

internal class Animal(val file: File, val color: Color)

/**
 * The animals that people choose as their picture. They are drawn from their files, because only a picture from a file
 * stays in memory: the one in a chat's header is then there from the first frame, as it is in the list.
 */
internal object AnimalPictures {
    private var all = emptyMap<Pair<Int, Int>, Animal>()

    /** Null for any other picture, and for an animal that this version doesn't have. */
    fun of(avatar: JSONObject?): Animal? {
        if (avatar?.string("kind") != "animal") return null
        if (all.isEmpty()) all = runCatching(::read).getOrDefault(emptyMap())
        return all[avatar.optInt("set") to avatar.optInt("index")]
    }

    private fun read(): Map<Pair<Int, Int>, Animal> {
        val folder = File(FriendsHost.home, "FriendsAnimals")
        val manifest = JSONObject(privateFile(File(folder, "manifest.json").path).readText())
        return manifest.entries("animals").mapNotNull { animal ->
            val file = File(folder, animal.string("svg"))
            if (runCatching { privateFile(file.path) }.isFailure) return@mapNotNull null
            (manifest.optInt("set") to animal.optInt("index", -1)) to Animal(file, Color(parseColor(animal.string("color"))))
        }.toMap()
    }
}

@Composable
internal fun AnimalPicture(animal: Animal, size: Dp) {
    Box(Modifier.size(size).background(animal.color.copy(alpha = .25f), CircleShape), Alignment.Center) {
        coil3.compose.AsyncImage(animal.file, null, Modifier.size(size * .8f))
    }
}
