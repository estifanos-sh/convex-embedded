package dev.convex.embedded.notes

import dev.convex.android.Float64
import kotlinx.serialization.KSerializer
import kotlinx.serialization.SerialName
import kotlinx.serialization.Serializable
import kotlinx.serialization.builtins.MapSerializer
import kotlinx.serialization.builtins.serializer
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.JsonElement
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive

@Serializable
@JvmInline
value class SpaceId(val raw: String)

@Serializable
@JvmInline
value class PageId(val raw: String)

@Serializable
@JvmInline
value class BlockId(val raw: String)

@Serializable
@JvmInline
value class UserId(val raw: String)

@Serializable
@JvmInline
value class MemberId(val raw: String)

@Serializable
@JvmInline
value class CommentId(val raw: String)

@Serializable
@JvmInline
value class InviteId(val raw: String)

@Serializable
@JvmInline
value class RevisionId(val raw: String)

@Serializable
@JvmInline
value class DeviceKey(val raw: String)

@Serializable
@JvmInline
value class InviteToken(val raw: String)

@Serializable
enum class SpaceKind(val wire: String) {
    @SerialName("shared")
    Shared("shared"),

    @SerialName("private")
    Private("private"),
}

@Serializable
enum class MemberRole(val wire: String, val label: String, val summary: String) {
    @SerialName("owner")
    Owner("owner", "Owner", "Writes pages and manages members"),

    @SerialName("editor")
    Editor("editor", "Editor", "Writes pages"),

    @SerialName("viewer")
    Viewer("viewer", "Viewer", "Reads pages"),
    ;

    val canEdit: Boolean
        get() = this != Viewer

    val isOwner: Boolean
        get() = this == Owner

    companion object {
        val inviteRoles: List<MemberRole> = listOf(Editor, Viewer)
    }
}

@Serializable
enum class LockKind {
    @SerialName("locked")
    Locked,

    @SerialName("unlocked")
    Unlocked,
}

@Serializable
data class MemberRow(
    @SerialName("_id") val id: MemberId,
    val space: SpaceId,
    val user: UserId,
    val name: String,
    val role: MemberRole,
)

@Serializable
data class TreeNode(
    @SerialName("_id") val key: String? = null,
    val parent: JsonElement? = null,
    val page: PageId,
)

@Serializable
data class SpaceRow(
    @SerialName("_id") val id: SpaceId,
    val kind: SpaceKind,
    val pages: List<TreeNode> = emptyList(),
) {
    val isPrivate: Boolean
        get() = kind == SpaceKind.Private
}

/** What a sealed text this device cannot open reads as. */
const val LOCKED = "🔒 Locked"

/**
 * A sealed field as an answer carries it: its value, or null where this device holds no key that
 * opens it and the answer carries its envelope's bytes in place, `{"$bytes": …}`
 * (docs/spec/fields/sealed.yaml, Delivered).
 */
fun <T> opened(field: JsonElement, serializer: KSerializer<T>): T? =
    if (field is JsonObject && "\$bytes" in field) null else Json.decodeFromJsonElement(serializer, field)

/** A block's props, sealed in a private space. */
val PROPS: KSerializer<Map<String, JsonElement>> = MapSerializer(String.serializer(), JsonElement.serializer())

@Serializable
data class PageRow(
    @SerialName("_id") val id: PageId,
    val space: SpaceId,
    val title: JsonElement,
    val icon: String? = null,
    val trashedAt: Float64? = null,
    val updatedAt: Float64,
) {
    /** The page's title, or [LOCKED] where this device cannot open it. */
    val name: String
        get() = opened(title, String.serializer()) ?: LOCKED
}

@Serializable
data class NameRow(val name: JsonElement) {
    val shown: String
        get() = opened(name, String.serializer()) ?: LOCKED
}

@Serializable
data class SpaceEntry(val member: MemberRow, val space: SpaceRow, val name: NameRow? = null)

@Serializable
data class MetaRow(val tags: List<String> = emptyList(), val locked: Boolean? = null)

@Serializable
data class PageEntry(val page: PageRow, val meta: MetaRow? = null)

@Serializable
data class Edited(val at: Float64, val by: String? = null)

@Serializable
data class Visit(val page: PageRow, val at: Float64)

@Serializable
data class Hit(
    @SerialName("_id") val id: BlockId,
    val page: PageId,
    val type: String,
    val text: String,
)

@Serializable
data class CommentRow(
    @SerialName("_id") val id: CommentId,
    @SerialName("_creationTime") val created: Float64,
    val author: UserId,
    val name: String,
    val body: JsonElement,
    val reactions: Float64,
) {
    val text: String
        get() = opened(body, String.serializer()) ?: LOCKED
}

@Serializable
data class KeysState(
    val kind: LockKind,
    val link: String? = null,
    val recovery: String? = null,
    val fingerprint: String,
    val unverified: List<UserId> = emptyList(),
    val request: String? = null,
) {
    val locked: Boolean
        get() = kind == LockKind.Locked
}

@Serializable
data class Invite(val token: InviteToken, val link: String)

@Serializable
data class Opened(val audience: SpaceId, val token: InviteToken)

@Serializable
data class InviteRow(
    @SerialName("_id") val id: InviteId,
    @SerialName("_creationTime") val created: Float64,
    val space: SpaceId,
    val role: MemberRole,
    val name: String,
)

@Serializable
data class Invited(val invite: InviteRow, val title: String? = null, val member: Boolean)

@Serializable
data class Inside(val user: UserId, val name: String)

@Serializable
data class DeviceRow(val device: DeviceKey, val name: String, val current: Boolean)

@Serializable
data class Revision(
    val revId: RevisionId,
    val origin: String,
    val status: String,
    val createdAt: Float64,
    val deleted: Boolean,
    val value: JsonElement? = null,
    val code: String? = null,
    val data: JsonElement? = null,
) {
    fun reason(): String =
        when (data.stringField("code")) {
            "LOCKED" -> "The page was locked before it arrived."
            "FORBIDDEN" -> "You could only read this space by the time it arrived."
            "MOVED" -> "Another edit moved it first."
            "NOT_FOUND" -> "The page was deleted before it arrived."
            else -> "The server didn’t accept it."
        }
}

@Serializable
data class SavedBlock(
    val block: BlockId,
    val depth: Float64,
    val type: String,
    val props: JsonElement,
    val content: JsonElement,
    val table: JsonElement? = null,
) {
    val row: BlockRow
        get() = BlockRow(id = block, type = type, sealedProps = props, sealedContent = content, table = table)
}

data class TreeRow(
    val page: PageId,
    val row: PageRow?,
    val depth: Int,
    val parent: PageId?,
    val children: Boolean,
)

class PageTree(nodes: List<TreeNode>, pages: Map<PageId, PageRow>, collapsed: Set<PageId>) {
    private class Node(val page: PageId, val parent: PageId?)

    private val nodes: List<Node>
    val rows: List<TreeRow>

    init {
        val byKey = HashMap<String, PageId>()
        for (node in nodes) node.key?.let { byKey[it] = node.page }
        this.nodes = nodes.map { node ->
            val parentKey = when (val parent = node.parent) {
                is JsonPrimitive -> if (parent.isString) parent.content else null
                else -> null
            }
            Node(node.page, parentKey?.let(byKey::get))
        }
        val parents = this.nodes.mapNotNullTo(HashSet()) { it.parent }
        val depth = HashMap<PageId, Int>()
        val hidden = HashSet<PageId>()
        val rows = ArrayList<TreeRow>()
        for (node in this.nodes) {
            val row = pages[node.page]
            val level = node.parent?.let { (depth[it] ?: 0) + 1 } ?: 0
            depth[node.page] = level
            if ((node.parent != null && node.parent in hidden) || row?.trashedAt != null) {
                hidden.add(node.page)
                continue
            }
            if (node.page in collapsed) hidden.add(node.page)
            rows.add(TreeRow(node.page, row, level, node.parent, node.page in parents))
        }
        this.rows = rows
    }

    fun last(parent: PageId?): PageId? = nodes.lastOrNull { it.parent == parent }?.page

    fun moved(page: PageId, where: Step): Pair<PageId?, PageId?>? {
        val node = nodes.firstOrNull { it.page == page } ?: return null
        val siblings = nodes.filter { it.parent == node.parent }.map { it.page }
        val at = siblings.indexOf(page)
        return when (where) {
            Step.Up -> if (at <= 0) null else node.parent to siblings.getOrNull(at - 2)
            Step.Down -> if (at < 0 || at >= siblings.size - 1) null else node.parent to siblings[at + 1]
            Step.In -> {
                val into = siblings.getOrNull(at - 1) ?: return null
                into to nodes.lastOrNull { it.parent == into }?.page
            }
            Step.Out -> {
                val parent = node.parent ?: return null
                nodes.firstOrNull { it.page == parent }?.parent to parent
            }
        }
    }

    enum class Step { Up, Down, In, Out }
}

data class Snippet(val text: String, val from: Int, val to: Int) {
    companion object {
        private const val CONTEXT = 40

        fun of(text: String, query: String): Snippet {
            val lower = text.lowercase()
            val words = query.lowercase().split(Regex("\\s+")).filter { it.isNotEmpty() }
            val word = words.firstOrNull { lower.indexOf(it) >= 0 } ?: return Snippet(text.take(2 * CONTEXT), 0, 0)
            val found = lower.indexOf(word)
            val start = maxOf(0, found - CONTEXT)
            val end = minOf(text.length, found + word.length + CONTEXT)
            val lead = if (start > 0) 1 else 0
            return Snippet(
                (if (start > 0) "…" else "") + text.substring(start, end) + (if (end < text.length) "…" else ""),
                found - start + lead,
                found - start + lead + word.length,
            )
        }
    }
}

internal fun JsonElement?.stringField(key: String): String? {
    val obj = when (this) {
        is JsonObject -> this
        else -> return null
    }
    return when (val field = obj[key]) {
        is JsonPrimitive -> if (field.isString) field.content else null
        else -> null
    }
}
