package org.telegram.friends

import android.view.View
import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.material3.LocalContentColor
import androidx.compose.material3.LocalTextStyle
import androidx.compose.material3.OutlinedTextFieldDefaults
import androidx.compose.material3.TextFieldColors
import androidx.compose.runtime.Composable
import androidx.compose.runtime.remember
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.drawWithContent
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.ColorFilter
import androidx.compose.ui.graphics.ImageBitmap
import androidx.compose.ui.graphics.RectangleShape
import androidx.compose.ui.graphics.Shape
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.graphics.drawOutline
import androidx.compose.ui.graphics.drawscope.DrawScope
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.semantics.SemanticsPropertyKey
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.AnnotatedString
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontStyle
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.VisualTransformation
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextDecoration
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.TextUnit
import androidx.compose.ui.unit.dp
import org.json.JSONObject

// What a feedback picture may show. Texts, fields, pictures and views of this package come through here, because
// a name in the same package wins over the star imports of Compose. Don't import those of Compose by name:
// they would go around this. Such texts are still found and covered while the picture is made, pictures are not.
//
// Everything is hidden unless it is known to be ours. A text is ours if it is written in this code: only the very
// instance of a literal is the interned one, never an equal text that a person wrote. Texts that the app puts
// together, or gets from the library's own catalog, are marked with asLabel().

/** For words of the interface, times and counts. Never for anything that can hold what a person wrote or a name. */
internal fun String.asLabel(): String = String(toCharArray()).intern()

internal fun isLabel(text: String) = text.length <= 400 && text.asLabel() === text

/** Says that a part of the screen decides itself what a feedback picture shows of it. */
internal val CoverKey = SemanticsPropertyKey<Unit>("FeedbackCover")

/** Draws a solid shape instead of the content while a feedback picture without personal content is made. */
internal fun Modifier.cover(color: Color = Color.Gray, shape: Shape = RectangleShape, shown: () -> Boolean = { false }) =
    semantics { this[CoverKey] = Unit }.drawWithContent {
        if (FeedbackPicture.hiding && !shown()) drawOutline(shape.createOutline(size, layoutDirection, this), color)
        else drawContent()
    }

/** For a page whose content never goes into a feedback: feedback from here comes without a picture. */
@Composable
internal fun FeedbackWithoutPicture() = androidx.compose.runtime.DisposableEffect(Unit) {
    Feedback.withoutPicture++
    onDispose { Feedback.withoutPicture-- }
}

private val bar = RoundedCornerShape(4.dp)

@Composable
private fun Modifier.coverText(color: Color, style: TextStyle, shown: () -> Boolean): Modifier {
    val ink = if (color != Color.Unspecified) color else if (style.color != Color.Unspecified) style.color else LocalContentColor.current
    return cover(ink.copy(alpha = .3f), bar, shown)
}

/** What the screens call half bold is Telegram's one bold weight, a little lighter than that. */
private fun weight(asked: FontWeight?) = if (asked == FontWeight.SemiBold) Texts.strong else asked

@Composable
internal fun Text(
    text: String, modifier: Modifier = Modifier, color: Color = Color.Unspecified, fontSize: TextUnit = TextUnit.Unspecified,
    fontStyle: FontStyle? = null, fontWeight: FontWeight? = null, fontFamily: FontFamily? = null,
    letterSpacing: TextUnit = TextUnit.Unspecified, textDecoration: TextDecoration? = null, textAlign: TextAlign? = null, lineHeight: TextUnit = TextUnit.Unspecified,
    overflow: TextOverflow = TextOverflow.Clip, softWrap: Boolean = true, maxLines: Int = Int.MAX_VALUE, minLines: Int = 1,
    style: TextStyle = LocalTextStyle.current, shown: Boolean = true, autoSize: androidx.compose.foundation.text.TextAutoSize? = null,
) = androidx.compose.material3.Text(remember(text) { text.legible() }, modifier.coverText(color, style) { shown && isLabel(text) }, color, fontSize = fontSize,
    fontStyle = fontStyle, fontWeight = weight(fontWeight), fontFamily = fontFamily, letterSpacing = letterSpacing, textDecoration = textDecoration,
    textAlign = textAlign, lineHeight = lineHeight, overflow = overflow, softWrap = softWrap, maxLines = maxLines,
    minLines = minLines, style = style, autoSize = autoSize)

@Composable
internal fun Text(
    text: AnnotatedString, modifier: Modifier = Modifier, color: Color = Color.Unspecified, fontSize: TextUnit = TextUnit.Unspecified,
    fontWeight: FontWeight? = null, textAlign: TextAlign? = null, lineHeight: TextUnit = TextUnit.Unspecified,
    overflow: TextOverflow = TextOverflow.Clip, maxLines: Int = Int.MAX_VALUE, style: TextStyle = LocalTextStyle.current,
    onTextLayout: (androidx.compose.ui.text.TextLayoutResult) -> Unit = {},
) = androidx.compose.material3.Text(text, modifier.coverText(color, style) { false }, color, fontSize = fontSize,
    fontWeight = weight(fontWeight), textAlign = textAlign, lineHeight = lineHeight, overflow = overflow, maxLines = maxLines, onTextLayout = onTextLayout, style = style)

@Composable
internal fun OutlinedTextField(
    value: String, onValueChange: (String) -> Unit, modifier: Modifier = Modifier, enabled: Boolean = true,
    readOnly: Boolean = false, textStyle: TextStyle = LocalTextStyle.current, label: @Composable (() -> Unit)? = null,
    placeholder: @Composable (() -> Unit)? = null, leadingIcon: @Composable (() -> Unit)? = null,
    trailingIcon: @Composable (() -> Unit)? = null, prefix: @Composable (() -> Unit)? = null,
    supportingText: @Composable (() -> Unit)? = null, isError: Boolean = false,
    visualTransformation: VisualTransformation = VisualTransformation.None,
    keyboardOptions: KeyboardOptions = KeyboardOptions.Default, keyboardActions: KeyboardActions = KeyboardActions.Default,
    singleLine: Boolean = false, maxLines: Int = if (singleLine) 1 else Int.MAX_VALUE, minLines: Int = 1,
    shape: Shape = OutlinedTextFieldDefaults.shape, colors: TextFieldColors = OutlinedTextFieldDefaults.colors(),
) = androidx.compose.material3.OutlinedTextField(value, onValueChange,
    modifier.cover(LocalContentColor.current.copy(alpha = .3f), shape) { value.isEmpty() }, enabled, readOnly, textStyle, label,
    placeholder, leadingIcon, trailingIcon, prefix, null, supportingText, isError, visualTransformation, keyboardOptions,
    keyboardActions, singleLine, maxLines, minLines, null, shape, colors)

@Composable
internal fun BasicTextField(
    value: String, onValueChange: (String) -> Unit, modifier: Modifier = Modifier, enabled: Boolean = true,
    textStyle: TextStyle = TextStyle.Default, keyboardOptions: KeyboardOptions = KeyboardOptions.Default,
    keyboardActions: KeyboardActions = KeyboardActions.Default, singleLine: Boolean = false,
    interactionSource: MutableInteractionSource? = null, cursorBrush: Brush = SolidColor(Color.Black),
    decorationBox: @Composable (@Composable () -> Unit) -> Unit = { it() },
) = androidx.compose.foundation.text.BasicTextField(value, onValueChange,
    modifier.cover(LocalContentColor.current.copy(alpha = .3f), bar) { value.isEmpty() }, enabled, textStyle = textStyle,
    keyboardOptions = keyboardOptions, keyboardActions = keyboardActions, singleLine = singleLine,
    interactionSource = interactionSource, cursorBrush = cursorBrush, decorationBox = decorationBox)

@Composable
internal fun Image(bitmap: ImageBitmap, contentDescription: String?, modifier: Modifier = Modifier,
                   contentScale: ContentScale = ContentScale.Fit) =
    androidx.compose.foundation.Image(bitmap, contentDescription, modifier.cover(), contentScale = contentScale)

@Composable
internal fun AsyncImage(model: Any?, contentDescription: String?, modifier: Modifier = Modifier, alpha: Float = 1f,
                        colorFilter: ColorFilter? = null, contentScale: ContentScale = ContentScale.Fit, shown: Boolean = false) =
    coil3.compose.AsyncImage(model, contentDescription, modifier.cover { shown }, alpha = alpha, colorFilter = colorFilter,
        contentScale = contentScale)

@Composable
internal fun Canvas(modifier: Modifier, onDraw: DrawScope.() -> Unit) =
    androidx.compose.foundation.Canvas(modifier.cover(), onDraw)

@Composable
internal fun <T : View> AndroidView(factory: (android.content.Context) -> T, modifier: Modifier = Modifier,
                                    update: (T) -> Unit = {}, shown: () -> Boolean = { false }) =
    androidx.compose.ui.viewinterop.AndroidView(factory, modifier.cover(shown = shown), update)

@Composable
internal fun FriendsAvatar(avatar: JSONObject?, size: Dp) = Box(Modifier.cover(shape = CircleShape), Alignment.Center) {
    val animal = remember(avatar?.toString()) { AnimalPictures.of(avatar) }
    if (animal != null) AnimalPicture(animal, size) else app.shenzhen.friends.plugin.FriendsAvatar(remember(avatar) { legibleFace(avatar) }, size)
}
