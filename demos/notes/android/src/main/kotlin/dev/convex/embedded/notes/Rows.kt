package dev.convex.embedded.notes

import sh.estifanos.convex.embedded.Float64
import kotlinx.serialization.ExperimentalSerializationApi
import kotlinx.serialization.KSerializer
import kotlinx.serialization.SerialName
import kotlinx.serialization.Serializable
import kotlinx.serialization.SerializationException
import kotlinx.serialization.descriptors.SerialDescriptor
import kotlinx.serialization.encoding.Decoder
import kotlinx.serialization.encoding.Encoder
import kotlinx.serialization.json.JsonClassDiscriminator
import kotlinx.serialization.json.JsonDecoder
import kotlinx.serialization.json.JsonElement
import kotlinx.serialization.json.JsonNull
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

/** The caller's `people` row as `people:me` answers it; null until the deployment names them. */
@Serializable
data class Person(val user: UserId, val name: String)

@Serializable
data class MemberRow(
    @SerialName("_id") val id: MemberId,
    val space: SpaceId,
    val user: UserId,
    val name: String,
    val role: MemberRole,
)

@Serializable
data class SpaceRow(
    @SerialName("_id") val id: SpaceId,
    val kind: SpaceKind,
) {
    val isPrivate: Boolean
        get() = kind == SpaceKind.Private
}

/** What a sealed text this device cannot open reads as. */
const val LOCKED = "🔒 Locked"

/**
 * A sealed field as an answer carries it: its value, or [Locked] where this device holds no key
 * that opens it and the answer carries its envelope's bytes in place, `{"$bytes": …}`
 * (docs/spec/fields/sealed.yaml, Delivered).
 */
@Serializable(with = SealedSerializer::class)
sealed class Sealed<out T> {
    data class Open<out T>(val value: T) : Sealed<T>()

    data class Locked(val envelope: JsonObject) : Sealed<Nothing>()

    /** The value, or `null` where this device cannot open it. */
    val opened: T?
        get() = when (this) {
            is Open -> value
            is Locked -> null
        }

    /** The value, or [locked] where this device cannot open it. */
    fun or(locked: @UnsafeVariance T): T = when (this) {
        is Open -> value
        is Locked -> locked
    }
}

/** A field's envelope, `{"$bytes": …}` alone, or null where it holds a value (docs/spec/fields/sealed.yaml, Delivered). */
internal fun envelope(field: JsonElement?): JsonObject? =
    (field as? JsonObject)?.takeIf { it.size == 1 && (it["\$bytes"] as? JsonPrimitive)?.isString == true }

/**
 * Decodes a sealed field with the decoder's own `Json`, the client's (ignoring unknown keys), as
 * part of decoding the answer, so a field that does not decode fails the answer, never a getter.
 */
class SealedSerializer<T>(private val value: KSerializer<T>) : KSerializer<Sealed<T>> {
    override val descriptor: SerialDescriptor = JsonElement.serializer().descriptor

    override fun deserialize(decoder: Decoder): Sealed<T> {
        val json = decoder as? JsonDecoder ?: throw SerializationException("A sealed field decodes only from JSON")
        val field = json.decodeJsonElement()
        val envelope = envelope(field)
        return if (envelope != null) {
            Sealed.Locked(envelope)
        } else {
            Sealed.Open(json.json.decodeFromJsonElement(value, field))
        }
    }

    override fun serialize(encoder: Encoder, value: Sealed<T>) = when (value) {
        is Sealed.Open -> encoder.encodeSerializableValue(this.value, value.value)
        is Sealed.Locked -> encoder.encodeSerializableValue(JsonObject.serializer(), value.envelope)
    }
}

@Serializable
data class PageRow(
    @SerialName("_id") val id: PageId,
    val space: SpaceId,
    /** The page it is under in its space's tree, null at the top level. */
    val parent: PageId? = null,
    val title: Sealed<String>,
    val icon: String? = null,
    val trashedAt: Float64? = null,
    val updatedAt: Float64,
) {
    /** The page's title, or [LOCKED] where this device cannot open it. */
    val name: String
        get() = title.or(LOCKED)
}

@Serializable
data class NameRow(val name: Sealed<String>) {
    val shown: String
        get() = name.or(LOCKED)
}

@Serializable
data class SpaceEntry(val member: MemberRow, val space: SpaceRow, val name: NameRow? = null, val seated: Boolean? = null) {
    /**
     * Whether this device's role writes here: an editor's or an owner's. A write that seals no
     * value, adds no member and removes none (an icon, a tag, a page's lock, a move, the trash, a
     * role, a link revoked) takes no key, so a locked device makes it too
     * (docs/spec/fields/sealed.yaml, Rooted).
     */
    val writable: Boolean get() = member.role.canEdit

    /**
     * Whether this device writes what this space seals, adds or removes a member: its role writes
     * and its keys are not locked, since a locked device trusts no audience
     * (docs/spec/sync/keys.yaml, Approved, Trusted; docs/spec/fields/sealed.yaml, Rooted).
     */
    fun editable(keys: KeysState?): Boolean = writable && keys?.locked != true
}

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
    val body: Sealed<String>,
    val reactions: Float64,
) {
    val text: String
        get() = body.or(LOCKED)
}

@Serializable
data class KeysState(
    val kind: LockKind,
    val link: String? = null,
    val recovery: String? = null,
    val fingerprint: String,
    val unverified: List<Unverified> = emptyList(),
    val request: String? = null,
) {
    val locked: Boolean
        get() = kind == LockKind.Locked
}

/**
 * A member this device has not verified: [UnverifiedKind.Unpinned], a key it has not pinned yet;
 * [UnverifiedKind.Changed], a space holding an older key of theirs than the one it now reads.
 */
@Serializable
data class Unverified(val user: UserId, val kind: UnverifiedKind)

@Serializable
enum class UnverifiedKind {
    @SerialName("unpinned")
    Unpinned,

    @SerialName("changed")
    Changed,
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

/** A write of a space's members the deployment refused, as `members:refused` answers it. */
@Serializable
data class RefusedMember(val member: MemberId, val revision: Revision)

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
    /** Why the deployment refused this write: the handler's own code where it threw one, else the
     * refusal's (demos/notes/lib/sentences.ts). */
    fun reason(): String =
        (data.stringField("code") ?: code)?.let(Sentences.refused::get) ?: Sentences.REFUSED_OTHER

    /** The code this refused write shows under Details: its own, where `Sentences.refused` has no
     * sentence for it (demos/notes/lib/refused.ts, unexplained). */
    fun unexplained(): String? {
        val named = data.stringField("code") ?: code
        return if (named?.let(Sentences.refused::get) == null) named ?: "No code" else null
    }
}

/**
 * One card of Home's "Not saved": the newest refusal at its place, a row's or a call's, as
 * `rev:unsaved` pages it (docs/spec/mutations/revisions.yaml, Refused).
 */
@OptIn(ExperimentalSerializationApi::class)
@Serializable
@JsonClassDiscriminator("subject")
sealed interface Unsaved {
    val revId: RevisionId
    val createdAt: Float64
    val code: String?
    val data: JsonElement?

    /** The page it stands for, or the call's own `revId` (docs/spec/mutations/revisions.yaml, Refused). */
    val place: String

    /** The call a replayed write's row keeps (docs/spec/mutations/revisions.yaml, Called). */
    @Serializable
    data class Kept(val path: String, val args: JsonElement)

    /** A row's write, its after-image kept in its table. */
    @Serializable
    @SerialName("row")
    data class Row(
        override val revId: RevisionId,
        val table: String,
        override val createdAt: Float64,
        val scope: String? = null,
        override val code: String? = null,
        override val data: JsonElement? = null,
        /** The row's after-image as its device showed it. */
        val value: JsonElement? = null,
        val call: Kept? = null,
        override val place: String,
    ) : Unsaved

    /** A call that kept no row's refusal, by its function path. */
    @Serializable
    @SerialName("call")
    data class Call(
        override val revId: RevisionId,
        val path: String,
        override val createdAt: Float64,
        override val code: String? = null,
        override val data: JsonElement? = null,
        override val place: String,
    ) : Unsaved

    /**
     * The page it names, by its place: a refused page's row, a row scoped to its page, or a call
     * whose place is not its own (demos/notes/lib/refused.ts, unsavedPage).
     */
    fun page(): String? = when (this) {
        is Row -> place.takeIf { table == "pages" || scope != null }
        is Call -> place.takeIf { it != revId.raw }
    }

    /** The call it keeps: a call's own, or a replayed write's on its row (demos/notes/lib/refused.ts, callOf). */
    private fun called(): Kept? = when (this) {
        is Row -> call
        is Call -> Kept(path, (data as? JsonObject)?.get("args") ?: JsonNull)
    }

    /** The handler's own code its error carried, else the refusal's (demos/notes/lib/refused.ts, called). */
    private fun named(): String? = when (this) {
        is Row -> data.stringField("code")
        is Call -> ((data as? JsonObject)?.get("failure") as? JsonObject)?.get("data").stringField("code")
    } ?: code

    /** Why the deployment refused it, in one plain sentence. */
    fun reason(): String = named()?.let(Sentences.refused::get) ?: Sentences.REFUSED_OTHER

    /** Whether History holds it: a write of the page row itself (demos/notes/lib/refused.ts, inHistory). */
    fun inHistory(): Boolean = this is Row && table == "pages"

    /** Its page banner's line (demos/notes/lib/refused.ts, noticeLine). */
    fun line(): String = if (inHistory()) "${reason()} It’s kept in the page’s history." else reason()

    /**
     * The text a refused block edit kept, to show and copy, a keystroke's call by the text it typed;
     * a sealed block's reads [LOCKED] (demos/notes/lib/refused.ts, keptText).
     */
    fun kept(): String? {
        val call = called()
            ?: return ((this as? Row)?.takeIf { it.table == "blocks" }?.value as? JsonObject)?.get("content")
                ?.let { it.stringField("text") ?: LOCKED }
        return (call.args as? JsonObject)
            ?.takeIf { call.path == "blocks:type" && it["text"].let { text -> text != null && text != JsonNull } }
            ?.let { it.stringField("text") ?: LOCKED }
    }

    /** The code it shows under Details, where `Sentences.refused` has no sentence for it. */
    fun unexplained(): String? = named().let { if (it?.let(Sentences.refused::get) == null) it ?: "No code" else null }

    /**
     * Its heading, the same in every state (demos/notes/lib/refused.ts, unsavedTitle): a call it
     * keeps by the arguments its person wrote, any other row by its table alone, never a value it kept.
     */
    fun title(): String {
        val call = called()
        val named = call?.path ?: (this as? Row)?.table.orEmpty()
        val what = Sentences.called[named] ?: Sentences.called[named.substringBefore(":")] ?: Sentences.CALLED_OTHER
        val title = call?.args.stringField("title")
        return if (title.isNullOrEmpty()) "Your $what wasn’t saved" else "Your $what “$title” wasn’t saved"
    }
}

@Serializable
data class SavedBlock(
    val block: BlockId,
    val depth: Float64,
    /** The key the block was made under, as its row holds it. */
    val key: String,
    val type: String,
    val props: Sealed<Map<String, JsonElement>>,
    val content: Sealed<BlockRow.Rich>,
    val table: JsonElement? = null,
) {
    val row: BlockRow
        get() = BlockRow(id = block, key = key, type = type, sealedProps = props, sealedContent = content, table = table)
}

/**
 * One page of a space's tree as the space screen shows it: its row, the pages above it, the
 * topmost first, and its neighbours among the siblings loaded so far.
 */
data class TreeRow(
    val row: PageRow,
    val above: List<PageId>,
    val earlier: PageId?,
    val previous: PageId?,
    val next: PageId?,
) {
    val page: PageId
        get() = row.id

    val depth: Int
        get() = above.size

    val parent: PageId?
        get() = above.lastOrNull()

    /** The `pages:move` place, parent then the sibling it goes after, of `step`; null where none. */
    fun moved(step: Step): Pair<PageId?, PageId?>? = when (step) {
        Step.Up -> previous?.let { parent to earlier }
        Step.Down -> next?.let { parent to it }
        Step.In -> previous?.let { it to null }
        Step.Out -> parent?.let { above.getOrNull(above.size - 2) to it }
    }

    enum class Step { Up, Down, In, Out }
}

/** A line of a space's tree: a page, or the line that reads the next page of a level. */
sealed interface TreeLine {
    /** The line's key in a lazy list: its page's id, or its level's. */
    val key: String

    data class Page(val row: TreeRow) : TreeLine {
        override val key: String
            get() = row.page.raw
    }

    data class More(val parent: PageId?, val depth: Int, val pages: Int, val tail: PagesState.Tail) : TreeLine {
        override val key: String
            get() = "more:${parent?.raw.orEmpty()}"
    }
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
