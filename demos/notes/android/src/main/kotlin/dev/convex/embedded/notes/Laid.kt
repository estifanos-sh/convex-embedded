package dev.convex.embedded.notes

import sh.estifanos.convex.embedded.OptimisticLocalStore
import kotlinx.serialization.json.JsonArray
import kotlinx.serialization.json.JsonElement
import kotlinx.serialization.json.JsonNull
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive
import kotlinx.serialization.json.contentOrNull

/**
 * The optimistic updates of a page's structural block writes, as `demos/notes/lib/laid.ts` lays
 * them for the TypeScript apps (docs/spec/mutations/optimistic.yaml, Plain): each lays its
 * mutation's rows over `pages:outline` and `pages:blocks` as the call is made, so the body reads
 * the block and moves the caret to it before the device's run answers. Every write names its block
 * by the key it was made under; a new block's row stands under an id minted from its key until the
 * run lands the row. A row this device cannot open is left as it is.
 */
object Laid {
    /** `blocks:insert`: a block of `text` under the block keyed `parent` after the one keyed `after`. */
    fun inserted(
        space: SpaceId,
        page: PageId,
        parent: String?,
        after: String?,
        key: String,
        type: String,
        props: Map<String, Any?>,
        text: String,
    ): OptimisticLocalStore.() -> Unit = {
        val above = parent?.let { row(this, page, it) }
        val before = after?.let { row(this, page, it) }
        if (row(this, page, key) == null && (parent == null || above != null) && (after == null || before != null)) {
            val under = above?.text("_id")
            val block = made(JsonPrimitive(space.raw), page, under, key, type, json(props), text)
            rows(this, page) { held, last -> if (last) held + block else held }
            orders(this, page) { within(it, JsonPrimitive(space.raw), page, under, minted(key), before?.text("_id")) }
        }
    }

    /** `blocks:split`: the block keyed `from` keeps its text before `at` of `base`, a block after it takes the rest. */
    fun parted(
        page: PageId,
        from: String,
        at: Int,
        key: String,
        type: String,
        props: Map<String, Any?>,
        base: String,
    ): OptimisticLocalStore.() -> Unit = {
        val source = row(this, page, from)?.takeIf { row(this, page, key) == null }
        val content = source?.let { rich(it["content"]) }
        val id = source?.text("_id")
        if (source != null && content != null && id != null) {
            val (head, tail) = cut(content, at, base)
            val parent = source.text("parent")
            val block = made(source["space"] ?: JsonNull, page, parent, key, type, json(props), tail.text)
            rows(this, page) { held, last ->
                held.map { if (it.text("_id") == id) written(it, head) else it } + if (last) listOf(block) else emptyList()
            }
            orders(this, page) { within(it, source["space"] ?: JsonNull, page, parent, minted(key), id) }
        }
    }

    /**
     * `blocks:merge`: `from`'s text joins the end of `to`'s, its children follow `to`'s (in its place
     * when it was one of them), and it leaves the page.
     */
    fun merged(page: PageId, from: String, to: String): OptimisticLocalStore.() -> Unit = {
        val block = row(this, page, from)
        val target = row(this, page, to)
        val taken = block?.let { rich(it["content"]) }
        val kept = target?.let { rich(it["content"]) }
        val id = block?.text("_id")
        val into = target?.text("_id")
        if (block != null && taken != null && kept != null && id != null && into != null) {
            val content = joined(kept, taken)
            rows(this, page) { held, _ ->
                held.filter { it.text("_id") != id }.map { if (it.text("_id") == into) written(it, content) else it }
            }
            orders(this, page) { held ->
                val left = held.firstOrNull { it.text("parent") == id }?.let(::blocks).orEmpty()
                val rest = held.filter { it.text("parent") != id }
                val placed = if (left.isNotEmpty() && rest.none { it.text("parent") == into }) {
                    rest + order(block["space"] ?: JsonNull, page, into, emptyList())
                } else {
                    rest
                }
                placed.map { order ->
                    val ids = blocks(order)
                    when {
                        order.text("parent") == into -> {
                            val at = ids.indexOf(id)
                            replaced(order, "blocks", ids(if (at >= 0) ids.subList(0, at) + left + ids.drop(at + 1) else ids + left))
                        }
                        order.text("parent") == block.text("parent") -> replaced(order, "blocks", ids(ids.filter { it != id }))
                        else -> order
                    }
                }
            }
        }
    }

    /** `blocks:convert`: the block keyed `key` becomes `type` with `props`, `strip` leaving the start of its text. */
    fun converted(page: PageId, key: String, type: String, props: Map<String, Any?>, strip: String): OptimisticLocalStore.() -> Unit = {
        val block = row(this, page, key)
        val current = block?.let { rich(it["content"]) }
        val id = block?.text("_id")
        if (current != null && id != null) {
            val content = stripped(current, strip) ?: current
            rows(this, page) { held, _ ->
                held.map {
                    if (it.text("_id") != id) it
                    else replaced(replaced(written(it, content), "type", JsonPrimitive(type)), "props", json(props))
                }
            }
        }
    }

    /** A plain argument value as the row holds it. */
    private fun json(value: Any?): JsonElement =
        when (value) {
            null -> JsonNull
            is JsonElement -> value
            is String -> JsonPrimitive(value)
            is Number -> JsonPrimitive(value)
            is Boolean -> JsonPrimitive(value)
            is Map<*, *> -> JsonObject(value.entries.associate { (key, item) -> key.toString() to json(item) })
            is List<*> -> JsonArray(value.map(::json))
            else -> JsonPrimitive(value.toString())
        }

    /** The id a new row's optimistic copy stands under until its run lands it: never sent anywhere. */
    private fun minted(key: String): String = "optimistic:$key"

    private fun JsonElement.text(field: String): String? = ((this as? JsonObject)?.get(field) as? JsonPrimitive)?.contentOrNull

    /**
     * `page`'s block rows as each `pages:blocks` page holds them, edited by `edit` and laid again;
     * `last` names the last page loaded, the one no other page continues from, which a new row joins.
     */
    private fun rows(store: OptimisticLocalStore, page: PageId, edit: (List<JsonElement>, Boolean) -> List<JsonElement>) {
        val pages = store.getAllQueries<JsonElement>("pages:blocks").filter {
            it.args.get<String>("id") == page.raw && (it.value as? JsonObject)?.get("page") is JsonArray
        }
        val cursors = pages.mapNotNull { it.args.get<JsonElement>("paginationOpts")?.text("cursor") }.toSet()
        for (query in pages) {
            val value = query.value as? JsonObject ?: continue
            val held = value["page"] as? JsonArray ?: continue
            val last = value.text("continueCursor")?.let { it !in cursors } ?: true
            store.setQuery<JsonElement>("pages:blocks", query.args, JsonObject(value + ("page" to JsonArray(edit(held, last)))))
        }
    }

    /** The row keyed `key` among `page`'s held block rows. */
    private fun row(store: OptimisticLocalStore, page: PageId, key: String): JsonObject? {
        for (query in store.getAllQueries<JsonElement>("pages:blocks")) {
            if (query.args.get<String>("id") != page.raw) continue
            val held = (query.value as? JsonObject)?.get("page") as? JsonArray ?: continue
            held.firstOrNull { it.text("key") == key }?.let { return it as? JsonObject }
        }
        return null
    }

    /** `page`'s orders, edited by `edit` and laid again, when the outline is held. */
    private fun orders(store: OptimisticLocalStore, page: PageId, edit: (List<JsonElement>) -> List<JsonElement>) {
        val held = store.getQuery<List<JsonElement>>("pages:outline", mapOf("id" to page.raw)) ?: return
        store.setQuery<List<JsonElement>>("pages:outline", mapOf("id" to page.raw), edit(held))
    }

    /** `id` placed after `after` (first when null) in the order of `parent`'s children. */
    private fun within(held: List<JsonElement>, space: JsonElement, page: PageId, parent: String?, id: String, after: String?): List<JsonElement> {
        val at = held.indexOfFirst { it.text("parent") == parent }
        if (at < 0) return held + order(space, page, parent, listOf(id))
        val list = blocks(held[at])
        val index = after?.let { list.indexOf(it) + 1 } ?: 0
        return held.mapIndexed { place, order ->
            if (place == at) replaced(order, "blocks", ids(list.subList(0, index) + id + list.drop(index))) else order
        }
    }

    private fun blocks(order: JsonElement): List<String> =
        ((order as? JsonObject)?.get("blocks") as? JsonArray)?.mapNotNull { (it as? JsonPrimitive)?.contentOrNull }.orEmpty()

    private fun ids(list: List<String>): JsonArray = JsonArray(list.map(::JsonPrimitive))

    private fun order(space: JsonElement, page: PageId, parent: String?, blocks: List<String>): JsonElement =
        JsonObject(
            mapOf(
                "_id" to JsonPrimitive(minted(parent ?: page.raw)),
                "_creationTime" to JsonPrimitive(0),
                "space" to space,
                "page" to JsonPrimitive(page.raw),
                "blocks" to ids(blocks),
            ) + (parent?.let { mapOf("parent" to JsonPrimitive(it)) } ?: emptyMap()),
        )

    /** A new block's row, as its insert writes it. */
    private fun made(space: JsonElement, page: PageId, parent: String?, key: String, type: String, props: JsonElement, text: String): JsonElement =
        written(
            JsonObject(
                mapOf(
                    "_id" to JsonPrimitive(minted(key)),
                    "_creationTime" to JsonPrimitive(0),
                    "space" to space,
                    "page" to JsonPrimitive(page.raw),
                    "key" to JsonPrimitive(key),
                    "type" to JsonPrimitive(type),
                    "props" to props,
                    "seen" to JsonObject(emptyMap()),
                ) + (parent?.let { mapOf("parent" to JsonPrimitive(it)) } ?: emptyMap()),
            ),
            Content(text, emptyList()),
        )

    private fun written(row: JsonElement, content: Content): JsonElement =
        replaced(replaced(row, "content", json(content.wire())), "text", JsonPrimitive(content.text))

    private fun replaced(row: JsonElement, field: String, value: JsonElement): JsonElement =
        (row as? JsonObject)?.let { JsonObject(it + (field to value)) } ?: row

    /** A row's plain rich text; null for an envelope this device cannot open (docs/spec/fields/sealed.yaml, Delivered). */
    private fun rich(content: JsonElement?): Content? {
        val fields = content as? JsonObject ?: return null
        val text = (fields["text"] as? JsonPrimitive)?.takeIf { it.isString }?.content ?: return null
        val held = fields["marks"] as? JsonArray ?: return null
        return Content(text, marks(BlockRow.Rich(text, held)).takeIf { it.size == held.size } ?: return null)
    }

    /** Enter at the UTF-16 offset `at` of `base`, the text the editor showed, as `cut` in `demos/notes/convex/lib/blocks.ts`. */
    private fun cut(content: Content, at: Int, base: String): Pair<Content, Content> {
        val text = content.text
        val point = text.codePointCount(0, mapped(text, base, at).coerceIn(0, text.length))
        val split = utf16(text, point)
        val scalars = text.codePointCount(0, text.length)
        return Content(text.substring(0, split), clipped(content.marks, 0, point)) to
            Content(text.substring(split), clipped(content.marks, point, scalars))
    }

    /** `block`'s text and marks after `target`'s, as `joined` in `demos/notes/convex/lib/blocks.ts`. */
    private fun joined(target: Content, block: Content): Content {
        val offset = target.text.codePointCount(0, target.text.length)
        return Content(target.text + block.text, target.marks + block.marks.map { it.copy(from = it.from + offset, to = it.to + offset) })
    }

    /** `strip` gone from the start of the text, as `stripped` in `demos/notes/convex/lib/blocks.ts`. */
    private fun stripped(content: Content, strip: String): Content? {
        if (strip.isEmpty() || !content.text.startsWith(strip)) return null
        val cut = strip.codePointCount(0, strip.length)
        return Content(content.text.substring(strip.length), shifted(content.marks, 0, cut, 0))
    }

    /** `demos/notes/lib/rich.ts`, `mapped`. */
    private fun mapped(current: String, base: String, at: Int): Int {
        if (base == current) return at
        var prefix = 0
        while (prefix < base.length && prefix < current.length && base[prefix] == current[prefix]) prefix++
        var suffix = 0
        while (suffix + prefix < base.length && suffix + prefix < current.length &&
            base[base.length - suffix - 1] == current[current.length - suffix - 1]
        ) {
            suffix++
        }
        return when {
            at <= prefix -> at
            at >= base.length - suffix -> at + current.length - base.length
            else -> current.length - suffix
        }
    }

    /** `demos/notes/lib/rich.ts`, `clipped`. */
    private fun clipped(marks: List<Mark>, from: Int, to: Int): List<Mark> =
        marks.mapNotNull { mark ->
            val start = maxOf(mark.from, from)
            val end = minOf(mark.to, to)
            if (end > start) mark.copy(from = start - from, to = end - from) else null
        }

    /** `demos/notes/lib/rich.ts`, `shifted`. */
    private fun shifted(marks: List<Mark>, from: Int, to: Int, inserted: Int): List<Mark> {
        val shift = inserted - (to - from)
        return marks.mapNotNull { mark ->
            when {
                mark.to <= from -> mark
                mark.from >= to -> mark.copy(from = mark.from + shift, to = mark.to + shift)
                else -> maxOf(from + inserted, mark.to + shift).let { end -> if (end > mark.from) mark.copy(to = end) else null }
            }
        }
    }
}
