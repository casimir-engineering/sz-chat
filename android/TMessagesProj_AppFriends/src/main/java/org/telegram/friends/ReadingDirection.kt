package org.telegram.friends

import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.style.TextDirection

/**
 * For codes, IDs and phone numbers. In a language written from right to left, the groups of a number would
 * otherwise stand in reverse order, and two people comparing a code would read different ones.
 */
internal fun TextStyle.leftToRight() = copy(textDirection = TextDirection.Ltr)
