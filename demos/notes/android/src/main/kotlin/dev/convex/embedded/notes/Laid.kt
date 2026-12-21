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
 * mutation's rows over the `pages:blocks` pages of the levels it changes as the call is made, so
 * the body reads the block and moves the caret to it before the device's run answers. Every write
 * names its block by the key it was made under; a new block's row stands under an id minted from
 * its key, at its place in the held page of its level, until the run lands the row with the order
 * it chose. A row this device cannot open is left as it is.
 */
object Laid {
    /** Where in a level a row is placed: first, after the row of an id, or last. */
    private sealed interface Place {
        data object First : Place

        data class After(val id: String) : Place

        data object End : Place
    }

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
            placed(this, page, under, before?.text("_id")?.let { Place.After(it) } ?: Place.First, listOf(block))
            nest(this, page, under)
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
            rows(this, page, setOf(id)) { held -> held.map { if (it.text("_id") == id) written(it, head) else it } }
            placed(this, page, parent, Place.After(id), listOf(block))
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
            val left = getAllQueries<JsonElement>("pages:blocks")
                .filter { it.args.get<String>("id") == page.raw && it.args.get<String>("parent") == id }
                .flatMap { ((it.value as? JsonObject)?.get("page") as? JsonArray).orEmpty() }
                .sortedBy { it.text("order").orEmpty() }
            val gone = left.mapNotNull { it.text("_id") }.toSet()
            if (left.isNotEmpty()) {
                val place = if (block.text("parent") == into) Place.After(id) else Place.End
                placed(this, page, into, place, left.map { replaced(it, "parent", JsonPrimitive(into)) })
            }
            rows(this, page, gone + id + into) { held ->
                held.filter { it.text("_id") != id && !(it.text("parent") == id && it.text("_id") in gone) }
                    .map { if (it.text("_id") == into) written(it, content) else it }
            }
            if (left.isNotEmpty()) nest(this, page, into)
        }
    }

    /** `blocks:convert`: the block keyed `key` becomes `type` with `props`, `strip` leaving the start of its text. */
    fun converted(page: PageId, key: String, type: String, props: Map<String, Any?>, strip: String): OptimisticLocalStore.() -> Unit = {
        val block = row(this, page, key)
        val current = block?.let { rich(it["content"]) }
        val id = block?.text("_id")
        if (current != null && id != null) {
            val content = stripped(current, strip) ?: current
            rows(this, page, setOf(id)) { held ->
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
     * `page`'s held `pages:blocks` pages that hold a row of an id in `ids`, edited by `edit` and laid
     * again: a page laid again is decoded again by its subscription, so a write lays only the pages
     * it edits. The store holds each page as its tree, which reading it as [JsonElement] returns
     * undecoded.
     */
    private fun rows(store: OptimisticLocalStore, page: PageId, ids: Set<String>, edit: (List<JsonElement>) -> List<JsonElement>) {
        for (query in store.getAllQueries<JsonElement>("pages:blocks")) {
            if (query.args.get<String>("id") != page.raw) continue
            val value = query.value as? JsonObject ?: continue
            val held = value["page"] as? JsonArray ?: continue
            if (held.none { it.text("_id") in ids }) continue
            store.setQuery<JsonElement>("pages:blocks", query.args, JsonObject(value + ("page" to JsonArray(edit(held)))))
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

    /**
     * `made` placed at `place` in the level beneath `parent` (the top level when null), in whichever
     * held page of the level holds that place. Each takes the order of the row before it there: the
     * run's row, with the order it chose, replaces the copy, and nothing on this device sorts by it.
     */
    private fun placed(store: OptimisticLocalStore, page: PageId, parent: String?, place: Place, made: List<JsonElement>) {
        for (query in store.getAllQueries<JsonElement>("pages:blocks")) {
            if (query.args.get<String>("id") != page.raw || query.args.get<String>("parent") != parent) continue
            val value = query.value as? JsonObject ?: continue
            val held = value["page"] as? JsonArray ?: continue
            val at = when (place) {
                Place.First -> if (query.args.get<JsonElement>("paginationOpts")?.text("cursor") == null) 0 else -1
                is Place.After -> held.indexOfFirst { it.text("_id") == place.id }.let { if (it < 0) -1 else it + 1 }
                Place.End -> if ((value["isDone"] as? JsonPrimitive)?.contentOrNull == "true") held.size else -1
            }
            if (at < 0) continue
            val order = held.getOrNull(at - 1)?.let { (it as? JsonObject)?.get("order") }
                ?: held.getOrNull(at)?.let { (it as? JsonObject)?.get("order") }
                ?: JsonPrimitive("")
            val laid = held.subList(0, at) + made.map { replaced(it, "order", order) } + held.subList(at, held.size)
            store.setQuery<JsonElement>("pages:blocks", query.args, JsonObject(value + ("page" to JsonArray(laid))))
            return
        }
    }

    /** The block of `id` has a block beneath it, as the write that gives it one sets. */
    private fun nest(store: OptimisticLocalStore, page: PageId, id: String?) {
        if (id == null) return
        rows(store, page, setOf(id)) { held ->
            held.map {
                if (it.text("_id") == id && (it as? JsonObject)?.get("nested") != JsonPrimitive(true)) {
                    replaced(it, "nested", JsonPrimitive(true))
                } else {
                    it
                }
            }
        }
    }

    /** A new block's row, as its insert writes it. */
    private fun made(space: JsonElement, page: PageId, parent: String?, key: String, type: String, props: JsonElement, text: String): JsonElement =
        written(
            JsonObject(
                mapOf(
                    "_id" to JsonPrimitive(minted(key)),
                    "_creationTime" to JsonPrimitive(0),
                    "space" to space,
                    "page" to JsonPrimitive(page.raw),
                    "order" to JsonPrimitive(""),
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
