package dev.convex.embedded.notes

import android.content.Intent
import android.graphics.BitmapFactory
import android.net.Uri
import androidx.annotation.DrawableRes
import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.gestures.awaitEachGesture
import androidx.compose.foundation.gestures.awaitFirstDown
import androidx.compose.foundation.gestures.awaitLongPressOrCancellation
import androidx.compose.foundation.gestures.detectTransformGestures
import androidx.compose.foundation.gestures.drag
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.IntrinsicSize
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.aspectRatio
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.systemBarsPadding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.text.input.OutputTransformation
import androidx.compose.foundation.text.input.TextFieldDecorator
import androidx.compose.material3.Checkbox
import androidx.compose.material3.ExperimentalMaterial3ExpressiveApi
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.LinearWavyProgressIndicator
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedCard
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableFloatStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.produceState
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.drawBehind
import androidx.compose.ui.draw.rotate
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.focus.onFocusChanged
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.ImageBitmap
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.hapticfeedback.HapticFeedbackType
import androidx.compose.ui.ExperimentalComposeUiApi
import androidx.compose.ui.input.key.Key
import androidx.compose.ui.input.key.KeyEventType
import androidx.compose.ui.input.key.isCtrlPressed
import androidx.compose.ui.input.key.isMetaPressed
import androidx.compose.ui.input.key.isShiftPressed
import androidx.compose.ui.input.key.key
import androidx.compose.ui.input.key.onInterceptKeyBeforeSoftKeyboard
import androidx.compose.ui.input.key.type
import androidx.compose.ui.input.key.utf16CodePoint
import androidx.compose.ui.input.pointer.changedToUp
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.input.pointer.positionChange
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalFocusManager
import androidx.compose.ui.platform.LocalHapticFeedback
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.onClick
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.AnnotatedString
import androidx.compose.ui.text.SpanStyle
import androidx.compose.ui.text.TextLayoutResult
import androidx.compose.ui.text.TextRange
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontStyle
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.style.TextDecoration
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.em
import androidx.compose.ui.unit.sp
import androidx.compose.ui.window.Dialog
import androidx.compose.ui.window.DialogProperties
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import java.net.URL
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.flow.distinctUntilChanged
import kotlinx.coroutines.flow.map
import kotlinx.coroutines.withContext
import kotlinx.serialization.json.JsonArray
import kotlinx.serialization.json.JsonElement
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive
import kotlinx.serialization.json.booleanOrNull
import kotlinx.serialization.json.doubleOrNull

data class Styles(val palette: Palette) {
    fun runs(rich: BlockRow.Rich): List<Triple<Int, Int, SpanStyle>> {
        val marks = marks(rich)
        if (marks.isEmpty()) return emptyList()
        val text = rich.text
        val cuts = sortedSetOf<Int>()
        for (mark in marks) {
            cuts.add(utf16(text, mark.from))
            cuts.add(utf16(text, mark.to))
        }
        val bounds = cuts.toList()
        val runs = ArrayList<Triple<Int, Int, SpanStyle>>()
        for (at in 0 until bounds.size - 1) {
            val from = bounds[at]
            val to = bounds[at + 1]
            val over = marks.filter { utf16(text, it.from) <= from && utf16(text, it.to) >= to }
            val style = combined(over) ?: continue
            runs.add(Triple(from, to, style))
        }
        return runs
    }

    private fun combined(marks: List<Mark>): SpanStyle? {
        var style = SpanStyle()
        var decorations = emptyList<TextDecoration>()
        var shown = false
        for (mark in marks) {
            val primitive = mark.value as? JsonPrimitive
            val on = primitive?.booleanOrNull != false
            val name = primitive?.takeIf { it.isString }?.content
            when (mark.key) {
                "bold" -> if (on) style = style.merge(SpanStyle(fontWeight = FontWeight.Bold))
                "italic" -> if (on) style = style.merge(SpanStyle(fontStyle = FontStyle.Italic))
                "underline" -> if (on) decorations = decorations + TextDecoration.Underline
                "strike" -> if (on) decorations = decorations + TextDecoration.LineThrough
                "code" -> if (on) {
                    style = style.merge(
                        SpanStyle(
                            fontFamily = FontFamily.Monospace,
                            background = palette.backgroundInset,
                            fontSize = 0.92.em,
                        ),
                    )
                }
                "link" -> {
                    style = style.merge(SpanStyle(color = palette.contentAccent))
                    decorations = decorations + TextDecoration.Underline
                }
                "textColor" -> color(name, text = true)?.let { style = style.merge(SpanStyle(color = it)) }
                "backgroundColor" -> color(name, text = false)?.let { style = style.merge(SpanStyle(background = it)) }
                else -> continue
            }
            shown = true
        }
        if (!shown) return null
        if (decorations.isNotEmpty()) {
            style = style.merge(SpanStyle(textDecoration = TextDecoration.combine(decorations.distinct())))
        }
        return style
    }

    private fun color(name: String?, text: Boolean): Color? =
        when (name) {
            "gray" -> if (text) palette.markGray else palette.washGray
            "brown" -> if (text) palette.markBrown else palette.washBrown
            "red" -> if (text) palette.markRed else palette.washRed
            "orange" -> if (text) palette.markOrange else palette.washOrange
            "yellow" -> if (text) palette.markYellow else palette.washYellow
            "green" -> if (text) palette.markGreen else palette.washGreen
            "blue" -> if (text) palette.markBlue else palette.washBlue
            "purple" -> if (text) palette.markPurple else palette.washPurple
            "pink" -> if (text) palette.markPink else palette.washPink
            else -> null
        }
}

data class Kind(
    val label: String,
    @param:DrawableRes val icon: Int,
    val type: String,
    val props: Map<String, Any?> = emptyMap(),
)

val KINDS = listOf(
    Kind("Text", R.drawable.ic_notes, "paragraph"),
    Kind("Heading 1", R.drawable.ic_format_h1, "heading", mapOf("level" to 1.0)),
    Kind("Heading 2", R.drawable.ic_format_h2, "heading", mapOf("level" to 2.0)),
    Kind("Heading 3", R.drawable.ic_format_h3, "heading", mapOf("level" to 3.0)),
    Kind("Bulleted list", R.drawable.ic_format_list_bulleted, "bulletListItem"),
    Kind("Numbered list", R.drawable.ic_format_list_numbered, "numberedListItem"),
    Kind("To-do list", R.drawable.ic_checklist, "checkListItem"),
    Kind("Toggle list", R.drawable.ic_chevron_right, "toggleListItem"),
    Kind("Quote", R.drawable.ic_format_quote, "quote"),
    Kind("Code", R.drawable.ic_data_object, "codeBlock"),
    Kind("Divider", R.drawable.ic_horizontal_rule, "divider"),
    Kind("Callout", R.drawable.ic_lightbulb, "callout"),
    Kind("Image", R.drawable.ic_image, "image"),
)

private fun BlockRow.number(key: String): Int? =
    (props[key] as? JsonPrimitive)?.doubleOrNull?.toInt()

private fun BlockRow.flag(key: String): Boolean =
    (props[key] as? JsonPrimitive)?.booleanOrNull ?: false

private fun BlockRow.text(key: String): String? =
    (props[key] as? JsonPrimitive)?.takeIf { it.isString }?.content

@Composable
fun proseOf(row: BlockRow?): TextStyle {
    val typography = MaterialTheme.typography
    val colors = MaterialTheme.colorScheme
    val prose = typography.bodyLarge.copy(
        color = colors.onSurface,
        fontSize = Theme.sizeText,
        lineHeight = 25.sp,
    )
    return when (row?.type) {
        "heading" -> when (row.number("level") ?: 1) {
            1 -> typography.headlineSmall.copy(
                color = colors.onSurface,
                fontSize = 22.sp,
                lineHeight = 28.sp,
                fontWeight = FontWeight.SemiBold,
            )
            2 -> typography.titleLarge.copy(
                color = colors.onSurface,
                fontSize = 19.sp,
                lineHeight = 25.sp,
                fontWeight = FontWeight.SemiBold,
            )
            else -> typography.titleMedium.copy(
                color = colors.onSurface,
                fontSize = 17.sp,
                lineHeight = 23.sp,
                fontWeight = FontWeight.SemiBold,
            )
        }
        "codeBlock" -> prose.copy(fontFamily = FontFamily.Monospace, fontSize = Theme.sizeLabel, lineHeight = 21.sp)
        "checkListItem" -> if (row.flag("checked")) {
            prose.copy(color = colors.onSurfaceVariant, textDecoration = TextDecoration.LineThrough)
        } else {
            prose
        }
        "quote" -> prose.copy(fontStyle = FontStyle.Italic, color = colors.onSurfaceVariant)
        else -> prose
    }
}

@OptIn(ExperimentalComposeUiApi::class)
@Composable
fun BlockItem(
    body: Body,
    entry: Body.Entry,
    editable: Boolean,
    lift: (key: String, first: Boolean, delta: Float) -> Unit,
    drop: (key: String) -> Unit,
    modifier: Modifier = Modifier,
) {
    val lifting by rememberUpdatedState(lift)
    val dropping by rememberUpdatedState(drop)
    val haptics = LocalHapticFeedback.current
    val block = body.block(entry.id) ?: return
    val row by block.rowState.collectAsStateWithLifecycle()
    val currentRow = row ?: return
    val colors = MaterialTheme.colorScheme
    val currentPalette = palette

    val selected by remember(body, entry.key) {
        body.selected.map { entry.key in it }.distinctUntilChanged()
    }.collectAsStateWithLifecycle(initialValue = entry.key in body.selected.value)

    val focused by remember(body, entry.key) {
        body.focus.map { it.block == entry.key }.distinctUntilChanged()
    }.collectAsStateWithLifecycle(initialValue = body.focus.value.block == entry.key)

    val dragged by remember(body, entry.key) {
        body.dragging.map { it == entry.key }.distinctUntilChanged()
    }.collectAsStateWithLifecycle(initialValue = body.dragging.value == entry.key)

    val focusTarget by remember(body, block) {
        body.focusTarget.map { (it as? FocusTarget.BlockAt)?.takeIf { target -> target.key == block.key } }.distinctUntilChanged()
    }.collectAsStateWithLifecycle(initialValue = null)

    val heldFocus by remember(body, block) {
        body.heldFocus.map { it == block.key }.distinctUntilChanged()
    }.collectAsStateWithLifecycle(initialValue = false)

    val requester = remember { FocusRequester() }
    var layout by remember { mutableStateOf<TextLayoutResult?>(null) }

    LaunchedEffect(focusTarget) {
        val aimed = focusTarget ?: return@LaunchedEffect
        requester.requestFocus()
        body.consumeFocus(aimed)
    }

    LaunchedEffect(currentRow.type, heldFocus) {
        if (!heldFocus) return@LaunchedEffect
        requester.requestFocus()
        body.consumeHeldFocus(block.key)
    }

    val runs = remember(currentPalette, currentRow.content) {
        Styles(currentPalette).runs(currentRow.content)
    }
    // A new OutputTransformation would restart the IME's input session and drop the keys it holds,
    // so the one transformation reads the current runs and the row's text they were read against.
    val currentRuns by rememberUpdatedState(runs)
    val currentText by rememberUpdatedState(currentRow.content.text)
    val richOutput = remember {
        OutputTransformation {
            // The field shows keystrokes its row has not answered yet: each run moves with them, as
            // the caret does when a read is laid (`Change`), so a mark never lags the text by a sync.
            val change = Change(currentText, asCharSequence().toString())
            val len = length
            for ((from, to, spanStyle) in currentRuns) {
                val s = change.after(from).coerceIn(0, len)
                val e = change.map(to).coerceIn(s, len)
                if (s < e) addStyle(spanStyle, s, e)
            }
        }
    }

    Row(
        modifier
            .fillMaxWidth()
            .background(
                if (selected) colors.secondaryContainer.copy(alpha = 0.65f) else Color.Transparent,
                RoundedCornerShape(Theme.radiusSmall),
            )
            .padding(end = 20.dp),
        verticalAlignment = Alignment.Top,
    ) {
        Box(
            Modifier
                .width(20.dp)
                .height(32.dp)
                .then(
                    if (editable) {
                        Modifier
                            // Keyed by the block's key: landed() moving its id mid-drag must not
                            // restart the gesture and strand the drag.
                            .pointerInput(entry.key) {
                                awaitEachGesture {
                                    val down = awaitFirstDown(requireUnconsumed = false)
                                    val held = awaitLongPressOrCancellation(down.id)
                                    val last = currentEvent.changes.firstOrNull { it.id == down.id } ?: return@awaitEachGesture
                                    val elapsed = last.uptimeMillis - down.uptimeMillis >= viewConfiguration.longPressTimeoutMillis
                                    if (held == null && !(last.pressed && elapsed)) {
                                        if (last.changedToUp() && !last.isConsumed && !elapsed) {
                                            last.consume()
                                            body.toggleSelect(entry.key)
                                        }
                                        return@awaitEachGesture
                                    }
                                    haptics.performHapticFeedback(HapticFeedbackType.LongPress)
                                    lifting(entry.key, true, if (held == null) (last.position - down.position).y else 0f)
                                    var dropped = false
                                    try {
                                        drag((held ?: last).id) { change ->
                                            lifting(entry.key, false, change.positionChange().y)
                                            change.consume()
                                        }
                                        currentEvent.changes.forEach { it.consume() }
                                        dropping(entry.key)
                                        dropped = true
                                    } finally {
                                        // A gesture cancelled mid-drag puts the block back where it was.
                                        if (!dropped) body.endDrag()
                                    }
                                }
                            }
                            .semantics {
                                contentDescription = "Move or select block"
                                onClick("Select block") {
                                    body.toggleSelect(entry.key)
                                    true
                                }
                            }
                    } else {
                        Modifier
                    },
                ),
            contentAlignment = Alignment.Center,
        ) {
            if (editable && (focused || selected || dragged)) {
                Icon(
                    painterResource(R.drawable.ic_drag_indicator),
                    contentDescription = null,
                    tint = colors.onSurfaceVariant.copy(alpha = 0.6f),
                    modifier = Modifier.size(14.dp),
                )
            }
        }
        if (entry.depth > 0) {
            Spacer(Modifier.width(20.dp * entry.depth))
        }
        Marker(body, currentRow, entry, editable)
        val content = Modifier.weight(1f)
        when {
            currentRow.type == "divider" -> HorizontalDivider(content.padding(vertical = 14.dp), color = colors.outlineVariant)
            currentRow.table != null -> Table(
                currentRow.table,
                content.padding(vertical = 6.dp),
                if (editable) { line, column, text -> body.cell(entry.id, line, column, text) } else null,
            )
            currentRow.type == "image" -> Picture(body, currentRow, content.padding(vertical = 6.dp))
            !currentRow.line -> FileCard(body, currentRow, content.padding(vertical = 6.dp))
            else -> {
                val prose = proseOf(currentRow)
                val field = @Composable { place: Modifier ->
                    BasicTextField(
                        state = block.field,
                        inputTransformation = block.input,
                        outputTransformation = richOutput,
                        readOnly = !editable,
                        textStyle = prose,
                        cursorBrush = SolidColor(colors.primary),
                        onTextLayout = { result -> layout = result() },
                        decorator = TextFieldDecorator { inner ->
                            Box {
                                val hint = placeholder(currentRow)
                                if (hint != null && block.field.text.isEmpty() && focused) {
                                    Text(hint, style = prose, color = colors.onSurfaceVariant.copy(alpha = 0.5f))
                                }
                                inner()
                            }
                        },
                        modifier = place
                            .focusRequester(requester)
                            .onFocusChanged { state -> body.onBlockFocus(entry.key, state.isFocused) }
                            .onInterceptKeyBeforeSoftKeyboard { event ->
                                editable && event.type == KeyEventType.KeyDown && keyed(body, block, event, layout)
                            }
                            .semantics { contentDescription = "Block ${currentRow.type}" },
                    )
                }
                when (currentRow.type) {
                    "codeBlock" -> Surface(
                        content.padding(vertical = 4.dp),
                        color = colors.surfaceContainerHigh,
                        shape = RoundedCornerShape(10.dp),
                    ) {
                        field(Modifier.fillMaxWidth().padding(horizontal = 14.dp, vertical = 10.dp))
                    }
                    "callout" -> Surface(
                        content.padding(vertical = 4.dp),
                        color = colors.surfaceContainerLow,
                        shape = RoundedCornerShape(12.dp),
                    ) {
                        Row(
                            Modifier
                                .border(1.dp, colors.outlineVariant.copy(alpha = 0.5f), RoundedCornerShape(12.dp))
                                .padding(horizontal = 12.dp, vertical = 10.dp),
                        ) {
                            Icon(
                                painterResource(R.drawable.ic_lightbulb),
                                contentDescription = null,
                                tint = colors.onSurfaceVariant,
                                modifier = Modifier.padding(end = 10.dp, top = 2.dp).size(18.dp),
                            )
                            field(Modifier.weight(1f))
                        }
                    }
                    "quote" -> {
                        val rule = colors.outline
                        field(
                            content
                                .drawBehind { drawRect(rule, Offset(0f, 4.dp.toPx()), Size(2.5.dp.toPx(), (size.height - 8.dp.toPx()).coerceAtLeast(0f))) }
                                .padding(start = 12.dp, top = 4.dp, bottom = 4.dp),
                        )
                    }
                    "heading" -> field(
                        content.padding(
                            top = if ((currentRow.number("level") ?: 1) == 1) 14.dp else 10.dp,
                            bottom = 3.dp,
                        ),
                    )
                    else -> field(content.padding(vertical = 4.dp))
                }
            }
        }
    }
}

private fun placeholder(row: BlockRow): String? =
    when (row.type) {
        "heading" -> "Heading ${row.number("level") ?: 1}"
        "paragraph" -> null
        "codeBlock" -> "Code"
        "quote" -> "Quote"
        "callout" -> "Callout"
        "checkListItem" -> "To-do"
        else -> "List"
    }

/**
 * A hardware key pressed in `own`'s field, carried out on the block holding the caret
 * ([Body.routed]), never left to the field: a character, Enter or Backspace is put at the caret's
 * block, which focus may not have followed yet, and then `own`'s layout says nothing of it. It is
 * taken before the soft keyboard, on the UI thread as the key arrives: through the keyboard it
 * would reach a field's input session, and one a split's focus move is closing drops it.
 */
private fun keyed(
    body: Body,
    own: Body.Block,
    event: androidx.compose.ui.input.key.KeyEvent,
    fieldLayout: TextLayoutResult?,
): Boolean {
    val block = body.routed(own)
    val lagging = block !== own
    val layout = fieldLayout.takeIf { !lagging }
    val selection = block.field.selection
    val command = event.isCtrlPressed || event.isMetaPressed
    if (command) {
        val key = when (event.key) {
            Key.B -> "bold"
            Key.I -> "italic"
            Key.U -> "underline"
            Key.E -> "code"
            Key.S, Key.X -> if (event.isShiftPressed) "strike" else null
            else -> null
        } ?: return false
        body.mark(block, key, true)
        return true
    }
    when (event.key) {
        Key.Enter, Key.NumPadEnter -> {
            block.put(0, "\n")
            return true
        }
        Key.Backspace -> {
            if (selection == TextRange(0)) body.backspace(block) else block.put(1, "")
            return true
        }
        Key.Tab -> {
            if (event.isShiftPressed) body.outdent(block.id) else body.indent(block.id)
            return true
        }
        Key.Escape -> if (body.slash.value != null) {
            body.dismissSlash()
            return true
        }
        Key.DirectionUp -> {
            if (event.isShiftPressed) {
                body.extendSelection(block.key, down = false)
                return true
            }
            val first = layout?.let { it.getLineForOffset(selection.start) == 0 } ?: true
            val previous = body.previous(block.id)
            if (first) {
                if (previous != null) {
                    body.requestFocus(FocusTarget.BlockAt(previous.key, TextRange(previous.field.text.length)))
                } else {
                    body.requestFocus(FocusTarget.TitleAt(Int.MAX_VALUE))
                }
                return true
            }
        }
        Key.DirectionDown -> {
            if (event.isShiftPressed) {
                body.extendSelection(block.key, down = true)
                return true
            }
            val last = layout?.let { it.getLineForOffset(selection.end) == it.lineCount - 1 } ?: true
            val next = body.following(block.id)
            if (last && next != null) {
                body.requestFocus(FocusTarget.BlockAt(next.key, TextRange(0)))
                return true
            }
        }
        Key.DirectionLeft -> if (selection == TextRange(0)) {
            val previous = body.previous(block.id)
            if (previous != null) {
                body.requestFocus(FocusTarget.BlockAt(previous.key, TextRange(previous.field.text.length)))
            } else {
                body.requestFocus(FocusTarget.TitleAt(Int.MAX_VALUE))
            }
            return true
        } else if (lagging) {
            block.place(TextRange(maxOf(0, selection.min - 1)))
            return true
        }
        Key.DirectionRight -> if (selection == TextRange(block.field.text.length)) {
            body.following(block.id)?.let {
                body.requestFocus(FocusTarget.BlockAt(it.key, TextRange(0)))
                return true
            }
        } else if (lagging) {
            block.place(TextRange(selection.max + 1))
            return true
        }
        else -> {
            val typed = event.utf16CodePoint
            if (typed > 0 && !Character.isISOControl(typed)) {
                block.put(0, String(Character.toChars(typed)))
                return true
            }
        }
    }
    return false
}

@Composable
private fun Marker(body: Body, row: BlockRow, entry: Body.Entry, editable: Boolean) {
    val colors = MaterialTheme.colorScheme
    val prose = proseOf(row)
    val collapsed by body.collapsed.collectAsStateWithLifecycle()
    val marker = Modifier.widthIn(min = 22.dp).padding(top = 4.dp)
    when (row.type) {
        "bulletListItem" -> Text(
            listOf("•", "◦", "▪")[entry.depth % 3],
            style = prose,
            color = colors.onSurfaceVariant,
            modifier = marker,
        )
        "numberedListItem" -> Text(
            "${entry.number}.",
            style = prose,
            color = colors.onSurfaceVariant,
            modifier = marker,
        )
        "checkListItem" -> Box(
            Modifier.width(28.dp).height(33.dp).padding(end = 4.dp),
            contentAlignment = Alignment.CenterStart,
        ) {
            Checkbox(
                checked = row.flag("checked"),
                onCheckedChange = { if (editable) body.check(row.id) },
                enabled = editable,
                modifier = Modifier.size(22.dp).semantics { contentDescription = "Done" },
            )
        }
        "toggleListItem" -> {
            val isCollapsed = row.id in collapsed
            Box(
                Modifier
                    .width(26.dp)
                    .height(33.dp)
                    .clip(RoundedCornerShape(13.dp))
                    .clickable { body.toggleCollapse(row.id) },
                contentAlignment = Alignment.CenterStart,
            ) {
                Icon(
                    painterResource(R.drawable.ic_chevron_right),
                    contentDescription = if (isCollapsed) "Expand" else "Collapse",
                    tint = colors.onSurfaceVariant,
                    modifier = Modifier
                        .size(20.dp)
                        .rotate(if (isCollapsed || body.children(row.id).isEmpty()) 0f else 90f),
                )
            }
        }
        else -> Unit
    }
}

fun slashKinds(query: String): List<Kind> {
    val wanted = query.trim().lowercase()
    if (wanted.isEmpty()) return KINDS
    return KINDS.filter { kind ->
        kind.label.lowercase().let { label ->
            label.startsWith(wanted) || label.split(' ').any { it.startsWith(wanted) }
        }
    }
}

/**
 * A table's cells in a grid that scrolls sideways; with [edit], each cell of a keyed row a field
 * whose text is written when it loses focus or its keyboard's Done is pressed.
 */
@Composable
private fun Table(table: JsonElement, modifier: Modifier, edit: ((String, Int, String) -> Unit)? = null) {
    val colors = MaterialTheme.colorScheme
    val focus = LocalFocusManager.current
    val rows = (table as? JsonArray).orEmpty()
    Column(
        modifier
            .horizontalScroll(rememberScrollState())
            .clip(MaterialTheme.shapes.small)
            .border(1.dp, colors.outlineVariant, MaterialTheme.shapes.small),
    ) {
        rows.forEachIndexed { index, line ->
            val cells = ((line as? JsonObject)?.get("cells") as? JsonArray).orEmpty()
            val key = ((line as? JsonObject)?.get("_id") as? JsonPrimitive)?.content
            Row(
                Modifier
                    .height(IntrinsicSize.Min)
                    .background(if (index == 0) colors.surfaceContainerHigh else Color.Transparent),
            ) {
                cells.forEachIndexed { column, cell ->
                    val text = (cell as? JsonPrimitive)?.takeIf { it.isString }?.content.orEmpty()
                    val style = if (index == 0) {
                        MaterialTheme.typography.labelLarge
                    } else {
                        MaterialTheme.typography.bodyMedium
                    }
                    val box = Modifier
                        .width(136.dp)
                        .fillMaxHeight()
                        .border(0.5.dp, colors.outlineVariant)
                        .padding(horizontal = 10.dp, vertical = 8.dp)
                    if (edit == null || key == null) {
                        Text(text, style = style, modifier = box)
                    } else {
                        var typed by remember(text) { mutableStateOf(text) }
                        BasicTextField(
                            value = typed,
                            onValueChange = { typed = it },
                            textStyle = style.copy(color = colors.onSurface),
                            cursorBrush = SolidColor(colors.primary),
                            keyboardOptions = KeyboardOptions(imeAction = ImeAction.Done),
                            keyboardActions = KeyboardActions(onDone = { focus.clearFocus() }),
                            modifier = box
                                .semantics { contentDescription = "Row ${index + 1}, column ${column + 1}" }
                                .onFocusChanged { if (!it.isFocused && typed != text) edit(key, column, typed) },
                        )
                    }
                }
            }
        }
    }
}

@Composable
fun KeptItem(saved: SavedBlock, number: Int) {
    val row = saved.row
    val colors = MaterialTheme.colorScheme
    val prose = proseOf(row)
    val depth = saved.depth.toInt()
    val styles = Styles(palette)
    val words = AnnotatedString(
        row.content.text,
        styles.runs(row.content).map { (from, to, style) -> AnnotatedString.Range(style, from, to) },
    )
    val content = Modifier.padding(start = 20.dp * depth)
    when {
        row.type == "divider" -> HorizontalDivider(content.padding(vertical = 14.dp), color = colors.outlineVariant)
        row.table != null -> Table(row.table, content.padding(vertical = 6.dp))
        !row.line -> Unit
        row.type == "codeBlock" -> Surface(
            content.fillMaxWidth().padding(vertical = 4.dp),
            color = colors.surfaceContainerHigh,
            shape = RoundedCornerShape(10.dp),
        ) {
            Text(words, style = prose, modifier = Modifier.padding(horizontal = 14.dp, vertical = 10.dp))
        }
        row.type == "callout" -> Surface(
            content.fillMaxWidth().padding(vertical = 4.dp),
            color = colors.surfaceContainerLow,
            shape = RoundedCornerShape(12.dp),
        ) {
            Row(Modifier.padding(horizontal = 12.dp, vertical = 10.dp)) {
                Icon(
                    painterResource(R.drawable.ic_lightbulb),
                    contentDescription = null,
                    tint = colors.onSurfaceVariant,
                    modifier = Modifier.padding(end = 10.dp, top = 2.dp).size(18.dp),
                )
                Text(words, style = prose, modifier = Modifier.weight(1f))
            }
        }
        row.type == "quote" -> {
            val rule = colors.outline
            Text(
                words,
                style = prose,
                modifier = content
                    .fillMaxWidth()
                    .drawBehind { drawRect(rule, Offset(0f, 4.dp.toPx()), Size(2.5.dp.toPx(), (size.height - 8.dp.toPx()).coerceAtLeast(0f))) }
                    .padding(start = 12.dp, top = 4.dp, bottom = 4.dp),
            )
        }
        else -> Row(content.fillMaxWidth(), verticalAlignment = Alignment.Top) {
            val marker = Modifier.widthIn(min = 22.dp).padding(top = 4.dp)
            when (row.type) {
                "bulletListItem" -> Text(listOf("•", "◦", "▪")[depth % 3], style = prose, color = colors.onSurfaceVariant, modifier = marker)
                "numberedListItem" -> Text("$number.", style = prose, color = colors.onSurfaceVariant, modifier = marker)
                "checkListItem" -> Checkbox(checked = row.flag("checked"), onCheckedChange = null, modifier = Modifier.size(22.dp))
                "toggleListItem" -> Icon(
                    painterResource(R.drawable.ic_chevron_right),
                    contentDescription = null,
                    tint = colors.onSurfaceVariant,
                    modifier = Modifier.padding(top = 6.dp, end = 4.dp).size(18.dp),
                )
            }
            val top = if (row.type == "heading") (if ((row.number("level") ?: 1) == 1) 14.dp else 10.dp) else 4.dp
            Text(words, style = prose, modifier = Modifier.weight(1f).padding(top = top, bottom = 4.dp))
        }
    }
}

@Composable
private fun resolvedAddress(body: Body, row: BlockRow): Body.Address {
    val url = row.text("url").orEmpty()
    val flow = remember(body, url) { body.resolve(url) }
    val address by flow.collectAsStateWithLifecycle(initialValue = Body.Address.Asked)
    return address
}

/** A picture's bytes: drawn, or refused by the read or the decoder. */
private sealed interface Fetched {
    data class Drawn(val image: ImageBitmap) : Fetched

    data object Failed : Fetched
}

@Composable
private fun Picture(body: Body, row: BlockRow, modifier: Modifier) {
    val url = row.text("url").orEmpty()
    val held = body.previews[url]
    val address = if (held == null) resolvedAddress(body, row) else null
    val fetched by produceState<Fetched?>(initialValue = held?.let(Fetched::Drawn), key1 = held, key2 = address) {
        when (address) {
            null, Body.Address.Asked -> Unit
            is Body.Address.Failed -> value = Fetched.Failed
            is Body.Address.At -> if (value == null) {
                value = withContext(Dispatchers.IO) {
                    runCatching { URL(address.url).openStream().use { it.readBytes() } }.getOrNull()?.let(::decode)
                }?.let(Fetched::Drawn) ?: Fetched.Failed
            }
        }
    }
    val image = when (val now = fetched) {
        is Fetched.Drawn -> now.image
        Fetched.Failed, null -> null
    }
    var viewing by remember { mutableStateOf(false) }

    val width = row.number("width") ?: image?.width
    val height = row.number("height") ?: image?.height
    Column(modifier) {
        val frame = Modifier
            .fillMaxWidth()
            .clip(MaterialTheme.shapes.medium)
            .then(
                if (width != null && height != null && width > 0 && height > 0) {
                    Modifier.aspectRatio(width.toFloat() / height)
                } else {
                    Modifier.height(180.dp)
                },
            )
        val shown = image
        if (shown != null) {
            Image(
                shown,
                contentDescription = row.text("caption")?.ifEmpty { null } ?: row.text("name"),
                contentScale = ContentScale.Crop,
                modifier = frame.clickable { viewing = true },
            )
        } else {
            Box(frame.background(MaterialTheme.colorScheme.surfaceContainerHigh), contentAlignment = Alignment.Center) {
                if (fetched == Fetched.Failed) {
                    Text(
                        "This image couldn’t be read.",
                        style = MaterialTheme.typography.bodySmall,
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                    )
                } else {
                    Icon(
                        painterResource(R.drawable.ic_image),
                        contentDescription = row.text("name"),
                        tint = MaterialTheme.colorScheme.onSurfaceVariant,
                    )
                }
            }
        }
        row.text("caption")?.takeIf { it.isNotEmpty() }?.let {
            Text(
                it,
                style = MaterialTheme.typography.bodySmall,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
                modifier = Modifier.padding(top = 6.dp),
            )
        }
    }
    val open = image
    if (viewing && open != null) {
        Viewer(open, row.text("name").orEmpty(), (address as? Body.Address.At)?.url) { viewing = false }
    }
}

private fun decode(bytes: ByteArray): ImageBitmap? =
    runCatching {
        val bounds = BitmapFactory.Options().apply { inJustDecodeBounds = true }
        BitmapFactory.decodeByteArray(bytes, 0, bytes.size, bounds)
        var sample = 1
        while (bounds.outWidth / (sample * 2) >= 1440) sample *= 2
        BitmapFactory.decodeByteArray(bytes, 0, bytes.size, BitmapFactory.Options().apply { inSampleSize = sample })?.asImageBitmap()
    }.getOrNull()

@Composable
private fun Viewer(image: ImageBitmap, name: String, address: String?, close: () -> Unit) {
    val context = LocalContext.current
    var scale by remember { mutableFloatStateOf(1f) }
    var offset by remember { mutableStateOf(Offset.Zero) }
    Dialog(onDismissRequest = close, properties = DialogProperties(usePlatformDefaultWidth = false)) {
        Box(Modifier.fillMaxSize().background(Color.Black)) {
            Image(
                image,
                contentDescription = name,
                contentScale = ContentScale.Fit,
                modifier = Modifier
                    .fillMaxSize()
                    .pointerInput(Unit) {
                        detectTransformGestures { _, pan, zoom, _ ->
                            scale = (scale * zoom).coerceIn(1f, 6f)
                            offset = if (scale == 1f) Offset.Zero else offset + pan
                        }
                    }
                    .graphicsLayer {
                        scaleX = scale
                        scaleY = scale
                        translationX = offset.x
                        translationY = offset.y
                    },
            )
            Row(Modifier.align(Alignment.TopEnd).systemBarsPadding().padding(8.dp)) {
                if (address != null && address.startsWith("http")) {
                    IconButton(
                        onClick = {
                            val send = Intent(Intent.ACTION_SEND).setType("text/plain").putExtra(Intent.EXTRA_TEXT, address)
                            context.startActivity(Intent.createChooser(send, name))
                        },
                    ) {
                        Icon(painterResource(R.drawable.ic_share), contentDescription = "Share", tint = Color.White)
                    }
                }
                IconButton(onClick = close) {
                    Icon(painterResource(R.drawable.ic_close), contentDescription = "Close", tint = Color.White)
                }
            }
        }
    }
}

@OptIn(ExperimentalMaterial3ExpressiveApi::class)
@Composable
fun UploadItem(upload: Body.Upload, depth: Int) {
    val colors = MaterialTheme.colorScheme
    val uploadState by upload.state.collectAsStateWithLifecycle()
    Column(
        Modifier
            .fillMaxWidth()
            .padding(start = 20.dp + 20.dp * depth, end = 20.dp, top = 6.dp, bottom = 6.dp),
    ) {
        Box {
            Image(
                upload.preview,
                contentDescription = upload.name,
                contentScale = ContentScale.Crop,
                modifier = Modifier
                    .fillMaxWidth()
                    .aspectRatio(upload.preview.width.toFloat() / upload.preview.height)
                    .clip(MaterialTheme.shapes.medium),
            )
            if (uploadState is Body.UploadState.Underway) {
                LinearWavyProgressIndicator(Modifier.align(Alignment.BottomCenter).fillMaxWidth().padding(16.dp))
            }
        }
        val failed = uploadState as? Body.UploadState.Failed
        if (failed != null) {
            Row(Modifier.fillMaxWidth().padding(top = 8.dp), verticalAlignment = Alignment.CenterVertically) {
                Icon(painterResource(R.drawable.ic_sync_problem), contentDescription = null, tint = colors.error)
                Spacer(Modifier.width(8.dp))
                Text(
                    if (failed.failure is Failure.Said) "Not saved: ${failed.failure.message}" else "Not saved",
                    style = MaterialTheme.typography.bodySmall,
                    color = colors.error,
                    modifier = Modifier.weight(1f),
                )
                TextButton(onClick = upload::store) { Text("Retry") }
            }
        }
    }
}

@Composable
private fun FileCard(
    body: Body,
    row: BlockRow,
    modifier: Modifier,
    @DrawableRes icon: Int = R.drawable.ic_attach_file,
) {
    val context = LocalContext.current
    val address = resolvedAddress(body, row)
    OutlinedCard(
        onClick = {
            if (address is Body.Address.At) context.startActivity(Intent(Intent.ACTION_VIEW, Uri.parse(address.url)))
        },
        enabled = address is Body.Address.At,
        shape = MaterialTheme.shapes.medium,
        modifier = modifier.fillMaxWidth(),
    ) {
        Row(Modifier.padding(horizontal = 16.dp, vertical = 14.dp), verticalAlignment = Alignment.CenterVertically) {
            Icon(painterResource(icon), contentDescription = null, tint = MaterialTheme.colorScheme.primary)
            Spacer(Modifier.width(12.dp))
            Column(Modifier.weight(1f)) {
                Text(
                    row.text("name")?.ifEmpty { null } ?: row.type.replaceFirstChar { it.uppercase() },
                    style = MaterialTheme.typography.titleSmall,
                )
                Text(
                    if (address is Body.Address.Failed) address.failure.told else row.type,
                    style = MaterialTheme.typography.bodySmall,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                )
            }
        }
    }
}

@Composable
fun BodyEnd(body: Body) {
    Box(
        Modifier
            .fillMaxWidth()
            .height(96.dp)
            .clickable(interactionSource = null, indication = null) { body.append() },
    )
}
