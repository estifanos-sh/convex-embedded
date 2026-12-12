package dev.convex.embedded.notes

import androidx.compose.runtime.derivedStateOf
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
import androidx.compose.foundation.gestures.drag
import androidx.compose.foundation.gestures.detectTransformGestures
import androidx.compose.foundation.layout.aspectRatio
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.systemBarsPadding
import androidx.compose.material3.ExperimentalMaterial3ExpressiveApi
import androidx.compose.material3.IconButton
import androidx.compose.material3.LinearWavyProgressIndicator
import androidx.compose.material3.TextButton
import androidx.compose.runtime.mutableFloatStateOf
import androidx.compose.ui.graphics.ImageBitmap
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.window.Dialog
import androidx.compose.ui.window.DialogProperties
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.IntrinsicSize
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.foundation.text.input.ExpandPolicy
import androidx.compose.foundation.text.input.TextFieldBuffer
import androidx.compose.foundation.text.input.TextFieldDecorator
import androidx.compose.material3.Checkbox
import androidx.compose.ui.text.AnnotatedString
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedCard
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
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
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.input.key.Key
import androidx.compose.ui.input.key.KeyEventType
import androidx.compose.ui.input.key.isCtrlPressed
import androidx.compose.ui.input.key.isMetaPressed
import androidx.compose.ui.input.key.isShiftPressed
import androidx.compose.ui.input.key.key
import androidx.compose.ui.input.key.onPreviewKeyEvent
import androidx.compose.ui.input.key.type
import androidx.compose.ui.input.pointer.changedToUp
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.input.pointer.positionChange
import androidx.compose.ui.hapticfeedback.HapticFeedbackType
import androidx.compose.ui.platform.LocalHapticFeedback
import androidx.compose.ui.semantics.onClick
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.SpanStyle
import androidx.compose.ui.text.TextLayoutResult
import androidx.compose.ui.text.TextRange
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontStyle
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextDecoration
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.em
import androidx.compose.ui.unit.sp
import java.net.URL
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext
import kotlinx.serialization.json.JsonArray
import kotlinx.serialization.json.JsonElement
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive
import kotlinx.serialization.json.booleanOrNull
import kotlinx.serialization.json.doubleOrNull

/**
 * How marks look: the keys and values BlockNote writes (`demos/notes/web/src/lib/blocks.ts`), the
 * theme's colors for `textColor` and `backgroundColor`, and a mark this editor has no look for kept
 * unshown.
 */
data class Styles(val palette: Palette) {
    /** The row's marks as runs of one combined style, in UTF-16 offsets of its text. */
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
            val on = (mark.value as? JsonPrimitive)?.booleanOrNull != false
            val name = (mark.value as? JsonPrimitive)?.takeIf { it.isString }?.content
            when (mark.key) {
                "bold" -> if (on) style = style.merge(SpanStyle(fontWeight = FontWeight.Bold))
                "italic" -> if (on) style = style.merge(SpanStyle(fontStyle = FontStyle.Italic))
                "underline" -> if (on) decorations = decorations + TextDecoration.Underline
                "strike" -> if (on) decorations = decorations + TextDecoration.LineThrough
                "code" -> if (on) style = style.merge(SpanStyle(fontFamily = FontFamily.Monospace, background = palette.backgroundInset, fontSize = 0.92.em))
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
        if (decorations.isNotEmpty()) style = style.merge(SpanStyle(textDecoration = TextDecoration.combine(decorations.distinct())))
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

/** A slash menu entry: what it is called, its icon, and the block it makes. */
data class Kind(val label: String, @param:DrawableRes val icon: Int, val type: String, val props: Map<String, Any?> = emptyMap())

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
)

private fun BlockRow.number(key: String): Int? = (props[key] as? JsonPrimitive)?.doubleOrNull?.toInt()

private fun BlockRow.flag(key: String): Boolean = (props[key] as? JsonPrimitive)?.booleanOrNull ?: false

private fun BlockRow.text(key: String): String? = (props[key] as? JsonPrimitive)?.takeIf { it.isString }?.content

/** The text style a block of [row]'s type writes in. */
@Composable
fun proseOf(row: BlockRow?): TextStyle {
    val typography = MaterialTheme.typography
    val colors = MaterialTheme.colorScheme
    val prose = typography.bodyLarge.copy(color = colors.onSurface, fontSize = Theme.sizeText, lineHeight = 26.sp)
    return when (row?.type) {
        "heading" -> when (row.number("level") ?: 1) {
            1 -> prose.copy(fontSize = Theme.sizeHeading1, lineHeight = 34.sp, fontWeight = FontWeight.Bold)
            2 -> prose.copy(fontSize = Theme.sizeHeading2, lineHeight = 28.sp, fontWeight = FontWeight.Bold)
            else -> prose.copy(fontSize = Theme.sizeHeading3, lineHeight = 25.sp, fontWeight = FontWeight.SemiBold)
        }
        "codeBlock" -> prose.copy(fontFamily = FontFamily.Monospace, fontSize = Theme.sizeLabel, lineHeight = 21.sp)
        "checkListItem" -> if (row.flag("checked")) prose.copy(color = colors.onSurfaceVariant, textDecoration = TextDecoration.LineThrough) else prose
        "quote" -> prose.copy(fontStyle = FontStyle.Italic)
        else -> prose
    }
}

/**
 * One block in the list: its drag handle, its marker (bullet, number, checkbox, toggle), and its
 * text field or, for a table, a file or an image, what it holds shown in place.
 */
@Composable
fun BlockItem(
    body: Body,
    entry: Body.Entry,
    lift: (id: String, first: Boolean, delta: Float) -> Unit,
    drop: (id: String) -> Unit,
    modifier: Modifier = Modifier,
) {
    val lifting by rememberUpdatedState(lift)
    val dropping by rememberUpdatedState(drop)
    val haptics = LocalHapticFeedback.current
    val block = body.block(entry.id) ?: return
    val row = block.row ?: return
    val colors = MaterialTheme.colorScheme
    // Each derived, so a change of focus, selection or drag recomposes the blocks it concerns,
    // never every visible one.
    val selected by remember(body, entry.id) { derivedStateOf { entry.id in body.selected } }
    val focused by remember(body, entry.id) { derivedStateOf { body.focused == entry.id } }
    val dragged by remember(body, entry.id) { derivedStateOf { body.dragging == entry.id } }
    val target by remember(body, block) { derivedStateOf { body.focus?.takeIf { it.id == block.id } } }
    val requester = remember { FocusRequester() }
    var layout by remember { mutableStateOf<TextLayoutResult?>(null) }
    LaunchedEffect(target) {
        val aimed = target ?: return@LaunchedEffect
        val length = block.field.text.length
        block.field.edit { selection = TextRange(minOf(aimed.selection.start, length), minOf(aimed.selection.end, length)) }
        requester.requestFocus()
        body.focus = null
    }
    LaunchedEffect(row.type) {
        if (body.held != block.id) return@LaunchedEffect
        requester.requestFocus()
        body.held = null
    }
    Row(
        modifier
            .fillMaxWidth()
            .background(if (selected) MaterialTheme.colorScheme.secondaryContainer else Color.Transparent, RoundedCornerShape(Theme.radiusSmall))
            .padding(start = 24.dp * entry.depth, end = 20.dp),
        verticalAlignment = Alignment.Top,
    ) {
        Box(
            Modifier
                .size(width = 24.dp, height = 36.dp)
                .clip(RoundedCornerShape(8.dp))
                .pointerInput(entry.id) {
                    // One detector decides between a tap and a hold, by the events' own times: a
                    // separate `clickable` also took a hold released in place as a tap, and on a
                    // loaded device the long-press timer can run behind the events it times.
                    awaitEachGesture {
                        val down = awaitFirstDown(requireUnconsumed = false)
                        val held = awaitLongPressOrCancellation(down.id)
                        val last = currentEvent.changes.firstOrNull { it.id == down.id } ?: return@awaitEachGesture
                        val elapsed = last.uptimeMillis - down.uptimeMillis >= viewConfiguration.longPressTimeoutMillis
                        if (held == null && !(last.pressed && elapsed)) {
                            if (last.changedToUp() && !last.isConsumed && !elapsed) {
                                last.consume()
                                body.select(entry.id)
                            }
                            return@awaitEachGesture
                        }
                        haptics.performHapticFeedback(HapticFeedbackType.LongPress)
                        lifting(entry.id, true, if (held == null) (last.position - down.position).y else 0f)
                        drag((held ?: last).id) { change ->
                            lifting(entry.id, false, change.positionChange().y)
                            change.consume()
                        }
                        currentEvent.changes.forEach { it.consume() }
                        dropping(entry.id)
                    }
                }
                .semantics {
                    contentDescription = "Move or select block"
                    onClick("Select block") {
                        body.select(entry.id)
                        true
                    }
                },
            contentAlignment = Alignment.Center,
        ) {
            Icon(
                painterResource(R.drawable.ic_drag_indicator),
                contentDescription = null,
                tint = if (focused || selected || dragged) palette.contentTertiary else Color.Transparent,
                modifier = Modifier.size(16.dp),
            )
        }
        Marker(body, row, entry)
        val content = Modifier.weight(1f)
        when {
            row.type == "divider" -> HorizontalDivider(content.padding(vertical = 18.dp), color = colors.outlineVariant)
            row.table != null -> Table(row.table, content.padding(vertical = 6.dp))
            row.type == "image" -> Picture(body, row, content.padding(vertical = 6.dp))
            !row.line -> FileCard(body, row, content.padding(vertical = 6.dp))
            else -> {
                val prose = proseOf(row)
                val field = @Composable { place: Modifier ->
                    BasicTextField(
                        state = block.field,
                        inputTransformation = block.input,
                        textStyle = prose,
                        cursorBrush = SolidColor(colors.primary),
                        onTextLayout = { result -> layout = result() },
                        decorator = TextFieldDecorator { inner ->
                            Box {
                                val hint = placeholder(row)
                                if (hint != null && block.field.text.isEmpty() && focused) {
                                    Text(hint, style = prose, color = colors.onSurfaceVariant.copy(alpha = 0.6f))
                                }
                                inner()
                            }
                        },
                        modifier = place
                            .focusRequester(requester)
                            .onFocusChanged { state ->
                                if (state.isFocused) body.focused = entry.id else if (body.focused == entry.id) body.focused = null
                            }
                            .onPreviewKeyEvent { event -> event.type == KeyEventType.KeyDown && keyed(body, block, event, layout) }
                            .semantics { contentDescription = "Block ${row.type}" },
                    )
                }
                when (row.type) {
                    "codeBlock" -> Surface(content.padding(vertical = 4.dp), color = MaterialTheme.colorScheme.surfaceContainerHigh, shape = RoundedCornerShape(Theme.radiusSmall)) {
                        field(Modifier.fillMaxWidth().padding(horizontal = 14.dp, vertical = 10.dp))
                    }
                    "callout" -> Surface(content.padding(vertical = 4.dp), color = MaterialTheme.colorScheme.surfaceContainer, shape = RoundedCornerShape(Theme.radiusSmall)) {
                        Row(Modifier.padding(horizontal = 12.dp, vertical = 10.dp)) {
                            Icon(painterResource(R.drawable.ic_lightbulb), contentDescription = null, tint = palette.contentSecondary, modifier = Modifier.padding(end = 10.dp, top = 2.dp).size(20.dp))
                            field(Modifier.weight(1f))
                        }
                    }
                    "quote" -> {
                        val rule = palette.contentPrimary
                        field(
                            content
                                .drawBehind { drawRect(rule, Offset.Zero, Size(3.dp.toPx(), size.height)) }
                                .padding(start = 14.dp, top = 5.dp, bottom = 5.dp),
                        )
                    }
                    "heading" -> field(content.padding(top = if ((row.number("level") ?: 1) == 1) 14.dp else 10.dp, bottom = 4.dp))
                    else -> field(content.padding(vertical = 5.dp))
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

/** A key on a hardware keyboard: the keys that move between blocks, split, join, indent and format. */
private fun keyed(body: Body, block: Body.Block, event: androidx.compose.ui.input.key.KeyEvent, layout: TextLayoutResult?): Boolean {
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
        Key.Backspace -> if (selection == TextRange(0)) {
            body.backspace(block)
            return true
        }
        Key.Tab -> {
            if (event.isShiftPressed) body.outdentLater(block.id) else body.indent(block.id)
            return true
        }
        Key.Escape -> if (body.slash != null) {
            body.slash = null
            return true
        }
        Key.DirectionUp -> {
            if (event.isShiftPressed) {
                body.extend(block.id, down = false)
                return true
            }
            val first = layout?.let { it.getLineForOffset(selection.start) == 0 } ?: true
            val previous = body.previous(block.id)
            if (first && previous != null) {
                body.focus = Body.Focus(previous.id, TextRange(previous.field.text.length))
                return true
            }
        }
        Key.DirectionDown -> {
            if (event.isShiftPressed) {
                body.extend(block.id, down = true)
                return true
            }
            val last = layout?.let { it.getLineForOffset(selection.end) == it.lineCount - 1 } ?: true
            val next = body.following(block.id)
            if (last && next != null) {
                body.focus = Body.Focus(next.id, TextRange(0))
                return true
            }
        }
        Key.DirectionLeft -> if (selection == TextRange(0)) {
            body.previous(block.id)?.let { body.focus = Body.Focus(it.id, TextRange(it.field.text.length)) }
            return true
        }
        Key.DirectionRight -> if (selection == TextRange(block.field.text.length)) {
            body.following(block.id)?.let { body.focus = Body.Focus(it.id, TextRange(0)) }
            return true
        }
        else -> {}
    }
    return false
}

@Composable
private fun Marker(body: Body, row: BlockRow, entry: Body.Entry) {
    val colors = MaterialTheme.colorScheme
    val prose = proseOf(row)
    val marker = Modifier.widthIn(min = 22.dp).padding(top = 5.dp)
    when (row.type) {
        "bulletListItem" -> Text(listOf("•", "◦", "▪")[entry.depth % 3], style = prose, color = palette.contentSecondary, modifier = marker)
        "numberedListItem" -> Text("${entry.number}.", style = prose, color = palette.contentSecondary, modifier = marker)
        "checkListItem" -> Checkbox(
            checked = row.flag("checked"),
            onCheckedChange = { body.check(row.id) },
            modifier = Modifier.size(36.dp).semantics { contentDescription = "Done" },
        )
        "toggleListItem" -> Box(
            Modifier.size(36.dp).clip(RoundedCornerShape(18.dp)).clickable { body.toggle(row.id) },
            contentAlignment = Alignment.Center,
        ) {
            Icon(
                painterResource(R.drawable.ic_chevron_right),
                contentDescription = if (row.id in body.collapsed) "Expand" else "Collapse",
                tint = colors.onSurfaceVariant,
                modifier = Modifier.rotate(if (row.id in body.collapsed || body.children(row.id).isEmpty()) 0f else 90f),
            )
        }
        else -> Spacer(Modifier.width(4.dp))
    }
}

/**
 * The kinds a slash command's [query] names, as `demos/notes/lib/kinds.ts` matches them: those a
 * word of whose name it starts, in the menu's order.
 */
fun slashKinds(query: String): List<Kind> {
    val wanted = query.trim().lowercase()
    if (wanted.isEmpty()) return KINDS
    return KINDS.filter { kind -> kind.label.lowercase().let { label -> label.startsWith(wanted) || label.split(' ').any { it.startsWith(wanted) } } }
}

/** A table, read only: each cell's text in a grid that scrolls sideways. */
@Composable
private fun Table(table: JsonElement, modifier: Modifier) {
    val colors = MaterialTheme.colorScheme
    val rows = ((table as? JsonObject)?.get("rows") as? JsonArray).orEmpty()
    Column(
        modifier
            .horizontalScroll(rememberScrollState())
            .clip(MaterialTheme.shapes.small)
            .border(1.dp, colors.outlineVariant, MaterialTheme.shapes.small),
    ) {
        rows.forEachIndexed { index, line ->
            val cells = ((line as? JsonObject)?.get("cells") as? JsonArray).orEmpty()
            // Each cell fills the row's tallest, so a wrapped cell's neighbours draw their borders as tall.
            Row(Modifier.height(IntrinsicSize.Min).background(if (index == 0) colors.surfaceContainerHigh else Color.Transparent)) {
                for (cell in cells) {
                    Text(
                        cellText(cell),
                        style = MaterialTheme.typography.bodyMedium,
                        modifier = Modifier.width(140.dp).fillMaxHeight().border(0.5.dp, colors.outlineVariant).padding(horizontal = 10.dp, vertical = 8.dp),
                    )
                }
            }
        }
    }
}

/**
 * A block as a savepoint kept it, to read: the editor's look with nothing to press or type. A file
 * or picture shows nothing, since a savepoint keeps its token, not what the device can show.
 */
@Composable
fun KeptItem(saved: SavedBlock, number: Int) {
    val row = saved.row
    val colors = MaterialTheme.colorScheme
    val prose = proseOf(row)
    val depth = saved.depth.toInt()
    val styles = Styles(palette)
    val words = AnnotatedString(row.content.text, styles.runs(row.content).map { (from, to, style) -> AnnotatedString.Range(style, from, to) })
    val content = Modifier.padding(start = 24.dp * depth)
    when {
        row.type == "divider" -> HorizontalDivider(content.padding(vertical = 18.dp), color = colors.outlineVariant)
        row.table != null -> Table(row.table, content.padding(vertical = 6.dp))
        !row.line -> {}
        row.type == "codeBlock" -> Surface(content.fillMaxWidth().padding(vertical = 4.dp), color = MaterialTheme.colorScheme.surfaceContainerHigh, shape = RoundedCornerShape(Theme.radiusSmall)) {
            Text(words, style = prose, modifier = Modifier.padding(horizontal = 14.dp, vertical = 10.dp))
        }
        row.type == "callout" -> Surface(content.fillMaxWidth().padding(vertical = 4.dp), color = MaterialTheme.colorScheme.surfaceContainer, shape = RoundedCornerShape(Theme.radiusSmall)) {
            Row(Modifier.padding(horizontal = 12.dp, vertical = 10.dp)) {
                Icon(painterResource(R.drawable.ic_lightbulb), contentDescription = null, tint = palette.contentSecondary, modifier = Modifier.padding(end = 10.dp, top = 2.dp).size(20.dp))
                Text(words, style = prose)
            }
        }
        row.type == "quote" -> {
            val rule = palette.contentPrimary
            Text(
                words,
                style = prose,
                modifier = content
                    .drawBehind { drawRect(rule, Offset.Zero, Size(3.dp.toPx(), size.height)) }
                    .padding(start = 14.dp, top = 5.dp, bottom = 5.dp),
            )
        }
        else -> Row(content.fillMaxWidth(), verticalAlignment = Alignment.Top) {
            val marker = Modifier.widthIn(min = 22.dp).padding(top = 5.dp)
            when (row.type) {
                "bulletListItem" -> Text(listOf("•", "◦", "▪")[depth % 3], style = prose, color = palette.contentSecondary, modifier = marker)
                "numberedListItem" -> Text("$number.", style = prose, color = palette.contentSecondary, modifier = marker)
                "checkListItem" -> Checkbox(checked = row.flag("checked"), onCheckedChange = null, enabled = false, modifier = Modifier.size(36.dp))
                "toggleListItem" -> Box(Modifier.size(36.dp), contentAlignment = Alignment.Center) {
                    Icon(painterResource(R.drawable.ic_chevron_right), contentDescription = null, tint = colors.onSurfaceVariant, modifier = Modifier.rotate(90f))
                }
                else -> {}
            }
            val top = if (row.type == "heading") (if ((row.number("level") ?: 1) == 1) 14.dp else 10.dp) else 5.dp
            Text(words, style = prose, modifier = Modifier.weight(1f).padding(top = top, bottom = if (row.type == "heading") 4.dp else 5.dp))
        }
    }
}

private fun cellText(cell: JsonElement): String {
    val content = (cell as? JsonObject)?.get("content") ?: cell
    fun text(item: JsonElement): String =
        when (item) {
            is JsonArray -> item.joinToString("") { text(it) }
            is JsonObject -> (item["text"] as? JsonPrimitive)?.content ?: item["content"]?.let(::text).orEmpty()
            else -> ""
        }
    return text(content)
}

/** The address a file block names, resolved as the web resolves it: a device file's token through `files:resolve`. */
@Composable
private fun resolved(body: Body, row: BlockRow): String? {
    val url = row.text("url").orEmpty()
    var address by remember(url) { mutableStateOf<String?>(null) }
    LaunchedEffect(url) { body.resolve(url).collect { address = it } }
    return address
}

/**
 * An image block: the picture this device stored shown at once, else the file storage answers,
 * in the frame its recorded size gives so the block never jumps; a tap opens it full screen.
 */
@Composable
private fun Picture(body: Body, row: BlockRow, modifier: Modifier) {
    val url = row.text("url").orEmpty()
    val held = body.previews[url]
    val address = if (held == null) resolved(body, row) else null
    var image by remember(url) { mutableStateOf(held) }
    var viewing by remember { mutableStateOf(false) }
    LaunchedEffect(address) {
        if (image != null) return@LaunchedEffect
        image = withContext(Dispatchers.IO) {
            when {
                address != null -> runCatching { URL(address).openStream().use { it.readBytes() } }.getOrNull()?.let(::decode)
                else -> null
            }
        }
    }
    val width = row.number("width") ?: image?.width
    val height = row.number("height") ?: image?.height
    Column(modifier) {
        val frame = Modifier.fillMaxWidth().clip(MaterialTheme.shapes.large)
            .then(if (width != null && height != null && width > 0 && height > 0) Modifier.aspectRatio(width.toFloat() / height) else Modifier.height(180.dp))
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
                Icon(painterResource(R.drawable.ic_image), contentDescription = row.text("name"), tint = MaterialTheme.colorScheme.onSurfaceVariant)
            }
        }
        row.text("caption")?.takeIf { it.isNotEmpty() }?.let {
            Text(it, style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant, modifier = Modifier.padding(top = 6.dp))
        }
    }
    val open = image
    if (viewing && open != null) Viewer(open, row.text("name").orEmpty(), address) { viewing = false }
}

/** An image's bytes decoded at most 1440 pixels wide, as the block shows it. */
private fun decode(bytes: ByteArray): ImageBitmap? =
    runCatching {
        val bounds = BitmapFactory.Options().apply { inJustDecodeBounds = true }
        BitmapFactory.decodeByteArray(bytes, 0, bytes.size, bounds)
        var sample = 1
        while (bounds.outWidth / (sample * 2) >= 1440) sample *= 2
        BitmapFactory.decodeByteArray(bytes, 0, bytes.size, BitmapFactory.Options().apply { inSampleSize = sample })?.asImageBitmap()
    }.getOrNull()

/** The image full screen: pinch to zoom, drag to pan, share, close. */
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
                modifier = Modifier.fillMaxSize()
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
                    IconButton(onClick = {
                        val send = Intent(Intent.ACTION_SEND).setType("text/plain").putExtra(Intent.EXTRA_TEXT, address)
                        context.startActivity(Intent.createChooser(send, name))
                    }) { Icon(painterResource(R.drawable.ic_share), contentDescription = "Share", tint = Color.White) }
                }
                IconButton(onClick = close) { Icon(painterResource(R.drawable.ic_close), contentDescription = "Close", tint = Color.White) }
            }
        }
    }
}

/** An image being stored: its picture at once, a progress line while it stores, and its failure with a retry. */
@OptIn(ExperimentalMaterial3ExpressiveApi::class)
@Composable
fun UploadItem(upload: Body.Upload, depth: Int) {
    val colors = MaterialTheme.colorScheme
    Column(Modifier.fillMaxWidth().padding(start = 32.dp + 24.dp * depth, end = 20.dp, top = 6.dp, bottom = 6.dp)) {
        Box {
            Image(
                upload.preview,
                contentDescription = upload.name,
                contentScale = ContentScale.Crop,
                modifier = Modifier.fillMaxWidth().aspectRatio(upload.preview.width.toFloat() / upload.preview.height).clip(MaterialTheme.shapes.large),
            )
            if (upload.failure == null) {
                LinearWavyProgressIndicator(Modifier.align(Alignment.BottomCenter).fillMaxWidth().padding(16.dp))
            }
        }
        upload.failure?.let { failure ->
            Row(Modifier.fillMaxWidth().padding(top = 8.dp), verticalAlignment = Alignment.CenterVertically) {
                Icon(painterResource(R.drawable.ic_sync_problem), contentDescription = null, tint = colors.error)
                Spacer(Modifier.width(8.dp))
                Text(if (failure is Failure.Said) "Not saved: ${failure.message}" else "Not saved", style = MaterialTheme.typography.bodySmall, color = colors.error, modifier = Modifier.weight(1f))
                TextButton(onClick = upload::store) { Text("Retry") }
            }
        }
    }
}

@Composable
private fun FileCard(body: Body, row: BlockRow, modifier: Modifier, @DrawableRes icon: Int = R.drawable.ic_attach_file) {
    val context = LocalContext.current
    val address = resolved(body, row)
    OutlinedCard(
        onClick = { address?.let { context.startActivity(Intent(Intent.ACTION_VIEW, Uri.parse(it))) } },
        enabled = address != null,
        shape = MaterialTheme.shapes.large,
        modifier = modifier.fillMaxWidth(),
    ) {
        Row(Modifier.padding(horizontal = 16.dp, vertical = 14.dp), verticalAlignment = Alignment.CenterVertically) {
            Icon(painterResource(icon), contentDescription = null, tint = MaterialTheme.colorScheme.primary)
            Spacer(Modifier.width(12.dp))
            Column(Modifier.weight(1f)) {
                Text(row.text("name")?.ifEmpty { null } ?: row.type.replaceFirstChar { it.uppercase() }, style = MaterialTheme.typography.titleSmall)
                Text(row.type, style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant)
            }
        }
    }
}

/** Lays the row's marks over the buffer's text as [styles] shows them, replacing the styles it held. */
fun TextFieldBuffer.restyle(styles: Styles, rich: BlockRow.Rich) {
    for (held in getSpanStyles(TextRange(0, length))) removeStyle(held)
    for ((from, to, style) in styles.runs(rich)) {
        if (from < to && to <= length) addStyle(style, TextRange(from, to), ExpandPolicy.InsideOnly)
    }
}

/** Space below the last block: a tap there writes at the end of the body. */
@Composable
fun BodyEnd(body: Body) {
    Box(Modifier.fillMaxWidth().height(120.dp).clickable(interactionSource = null, indication = null) { body.append() })
}
