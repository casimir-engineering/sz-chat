package org.telegram.friends

import androidx.compose.foundation.layout.size
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.material3.*
import androidx.compose.runtime.Composable
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.compositeOver
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.unit.dp

/** The room under the last chat, so that neither the pencil nor the button above it covers anything. */
internal val UnderPencil = 90.dp
internal val UnderAssistant = 150.dp

/** The second round button, above the pencil: smaller and quieter than it. */
@Composable
internal fun AssistantButton(modifier: Modifier = Modifier, open: () -> Unit) {
    val colors = MaterialTheme.colorScheme
    // Stands out a little from the list, by day and by night.
    FloatingActionButton(open, modifier.size(44.dp), shape = CircleShape, containerColor = colors.onSurface.copy(alpha = .1f).compositeOver(colors.background),
        contentColor = colors.primary) {
        Icon(painterResource(R.drawable.msg_bot), "Assistant", Modifier.size(24.dp))
    }
}
