package org.telegram.friends

import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.material3.Icon
import androidx.compose.runtime.Composable
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.unit.TextUnit
import androidx.compose.ui.unit.dp

/** The small sign in front of a folder's name, as high as the capitals of a [text] of this size. */
@Composable
internal fun FolderSign(text: TextUnit) {
    val high = with(LocalDensity.current) { text.toDp() } * .74f
    Icon(painterResource(R.drawable.list_folder), "Folder", Modifier.padding(end = 5.dp).size(high * 16 / 13, high), tint = Tones.chatPin.now)
}
