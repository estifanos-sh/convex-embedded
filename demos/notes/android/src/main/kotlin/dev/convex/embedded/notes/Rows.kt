package dev.convex.embedded.notes

import dev.convex.android.Float64
import kotlinx.serialization.SerialName
import kotlinx.serialization.Serializable
import kotlinx.serialization.json.JsonElement
import kotlinx.serialization.json.JsonPrimitive

/** A space's member as `members:list` and `spaces:list` answer one. */
@Serializable
data class MemberRow(
    @SerialName("_id") val id: String,
    val space: String,
    val user: String,
    val name: String,
    val role: String,
)

/** One node of a space's `pages` tree (`e.tree`): its key, its parent's key (absent at the top), and the page. */
@Serializable
data class TreeNode(
    @SerialName("_id") val key: String? = null,
    val parent: JsonElement? = null,
    val page: String,
)

@Serializable
data class SpaceRow(
    @SerialName("_id") val id: String,
    val kind: String,
    val pages: List<TreeNode> = emptyList(),
) {
    val private: Boolean
        get() = kind == "private"
}

/** A page as `pages:list`, `pages:search`, `pages:trashed` and `pages:get` answer it, a private title opened. */
@Serializable
data class PageRow(
    @SerialName("_id") val id: String,
    val space: String,
    val title: String,
    val sealed: String? = null,
    val icon: String? = null,
    val trashedAt: Float64? = null,
    val updatedAt: Float64,
) {
    /** The page's name: a shared page's merged title, a private one's opened `sealed`. */
    val name: String
        get() = sealed ?: title
}

/** A space's name row: a shared space's `name`, a private one's `sealed`, opened. */
@Serializable
data class NameRow(val name: String, val sealed: String? = null) {
    val shown: String
        get() = sealed ?: name
}

/** One of the caller's spaces as `spaces:list` answers it: a private space's name is left out. */
@Serializable
data class SpaceEntry(val member: MemberRow, val space: SpaceRow, val name: NameRow? = null)

@Serializable
data class MetaRow(val tags: List<String> = emptyList(), val locked: Boolean? = null)

/** `pages:get`'s answer: the page and its tags and lock. */
@Serializable
data class PageEntry(val page: PageRow, val meta: MetaRow? = null)

/** `pages:edited`'s answer: when the page was last written, and by which other member, if one. */
@Serializable
data class Edited(val at: Float64, val by: String? = null)

/** One page this device opened, as `local/recent:list` answers it. */
@Serializable
data class Visit(val page: PageRow, val at: Float64)

/** A block whose text matched, as `blocks:search` answers it. */
@Serializable
data class Hit(
    @SerialName("_id") val id: String,
    val page: String,
    val type: String,
    val text: String,
)

@Serializable
data class CommentRow(
    @SerialName("_id") val id: String,
    @SerialName("_creationTime") val created: Float64,
    val author: String,
    val name: String,
    val body: String,
    val sealed: String? = null,
    val reactions: Float64,
) {
    val text: String
        get() = sealed ?: body
}

/**
 * This device's keys as `_embedded/keys:state` answers them: it holds the codes, so it is never
 * logged. `request` lands with the tap approval (the tap-approval design); until then it is absent.
 */
@Serializable
data class KeysState(
    val kind: String,
    val link: String? = null,
    /** The recovery code the slot holds: shown until confirmed while unlocked, and on a locked device that holds one. */
    val recovery: String? = null,
    val fingerprint: String,
    val unverified: List<String> = emptyList(),
    val request: String? = null,
) {
    val locked: Boolean
        get() = kind == "locked"
}

/** What `_embedded/keys:invite` answers: the token the application's invite row keeps, and the link the share carried, shown as a code to scan. */
@Serializable
data class Invite(val token: String, val link: String)

/** What `_embedded/keys:unlock` answers for an invite link's text: the space it names and the invite's token. */
@Serializable
data class Opened(val audience: String, val token: String)

/** An invite link's row, as `invites:list` and `invites:get` answer it: whoever opens it first joins as [role]. */
@Serializable
data class InviteRow(
    @SerialName("_id") val id: String,
    @SerialName("_creationTime") val created: Float64,
    val space: String,
    val role: String,
    /** Who made the link. */
    val name: String,
)

/** `invites:get`'s answer: the row, the space's name (null for a private space's, which is sealed), and whether the caller is in it. */
@Serializable
data class Invited(val invite: InviteRow, val title: String? = null, val member: Boolean)

/** One person in the space an invite names, as `invites:members` lists them. */
@Serializable
data class Inside(val user: String, val name: String)

/** One of the account's devices, as `_embedded/keys:devices` lists it. */
@Serializable
data class DeviceRow(val device: String, val name: String, val current: Boolean)

/** A revision of a page, as `rev:list` answers it. */
@Serializable
data class Revision(
    val revId: String,
    val origin: String,
    val status: String,
    val createdAt: Float64,
    val deleted: Boolean,
    val value: JsonElement? = null,
    val code: String? = null,
    val data: JsonElement? = null,
)

/** A block a savepoint kept, at its depth in the page, as `rev:blocks` returns it. */
@Serializable
data class SavedBlock(
    val block: String,
    val depth: Float64,
    val type: String,
    val props: Map<String, JsonElement> = emptyMap(),
    val content: BlockRow.Rich = BlockRow.Rich("", emptyList()),
    val table: JsonElement? = null,
) {
    val row: BlockRow
        get() = BlockRow(id = block, type = type, plainProps = props, plainContent = content, table = table)
}

/** One visible row of a space's page tree, as the sidebar draws it. */
data class TreeRow(val page: String, val row: PageRow?, val depth: Int, val parent: String?, val children: Boolean)

/**
 * A space's page tree as the sidebar shows it: the space row's tree in pre-order joined to the page
 * rows loaded so far, a trashed page hiding with its subpages, as `demos/notes/lib/workspace.ts`
 * builds it for the web.
 */
class PageTree(nodes: List<TreeNode>, pages: Map<String, PageRow>, collapsed: Set<String>) {
    private class Node(val page: String, val parent: String?)

    private val nodes: List<Node>
    val rows: List<TreeRow>

    init {
        val byKey = HashMap<String, String>()
        for (node in nodes) node.key?.let { byKey[it] = node.page }
        this.nodes = nodes.map { node ->
            val parent = (node.parent as? JsonPrimitive)?.takeIf { it.isString }?.content
            Node(node.page, parent?.let(byKey::get))
        }
        val parents = this.nodes.mapNotNullTo(HashSet()) { it.parent }
        val depth = HashMap<String, Int>()
        val hidden = HashSet<String>()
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

    /** A page's ancestors, nearest last. */
    fun path(page: String): List<String> {
        val parents = nodes.associate { it.page to it.parent }
        val out = ArrayList<String>()
        var at = parents[page]
        while (at != null) {
            out.add(0, at)
            at = parents[at]
        }
        return out
    }

    /** The last subpage of [parent] (a top-level page when null). */
    fun last(parent: String?): String? = nodes.lastOrNull { it.parent == parent }?.page

    /** Where a move of [page] one step [where] goes: the `pages:move` parent and after, or null when it cannot. */
    fun moved(page: String, where: Step): Pair<String?, String?>? {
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

/** The line of [text] around the first word of [query] it holds, the match's offsets in it. */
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
