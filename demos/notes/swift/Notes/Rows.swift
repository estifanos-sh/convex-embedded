import ConvexEmbedded
import Foundation

struct DocumentID<Row>: RawRepresentable, Codable, Hashable, Sendable, ConvexEncodable {
  let rawValue: String
}

typealias PageID = DocumentID<PageRow>
typealias SpaceID = DocumentID<SpaceRow>

// The rows the workspace's functions answer (`demos/notes/convex/lib/rows.ts`), a private space's
// sealed fields opened by the client, or `Sealed.locked` where this device cannot open one.

/// A sealed field as an answer carries it: its value, or its envelope's bytes where this device
/// holds no key that opens it (docs/spec/fields/sealed.yaml, Delivered).
enum Sealed<Value: Decodable & Equatable>: Decodable, Equatable {
  case open(Value)
  case locked

  init(from decoder: Decoder) throws {
    let field = try decoder.singleValueContainer()
    if let envelope = try? field.decode([String: String].self), envelope.count == 1, envelope["$bytes"] != nil {
      self = .locked
    } else {
      self = .open(try field.decode(Value.self))
    }
  }

  /// The value, or nil where this device cannot open it.
  var opened: Value? {
    if case .open(let value) = self { value } else { nil }
  }

  /// The value, or `locked` where this device cannot open it.
  func or(_ locked: Value) -> Value {
    if case .open(let value) = self { value } else { locked }
  }
}

/// What a sealed text this device cannot open reads as.
let lockedText = "🔒 Locked"

/// A page as `pages:list`, `pages:children`, `pages:search`, `pages:get` and `local/pins:pinned`
/// answer it.
struct PageRow: Decodable, Equatable, Identifiable, Hashable {
  let _id: PageID
  let space: SpaceID
  /// The page it is under in its space's tree, nil at the top level.
  let parent: PageID?
  let title: Sealed<String>
  let icon: String?
  @ConvexFloat var updatedAt: Double
  @OptionalConvexFloat var trashedAt: Double?

  var id: PageID { _id }

  /// The page's name, or `lockedText` where this device cannot open it.
  var name: String { title.or(lockedText) }

  /// The name as a list shows it, "Untitled" while it is empty.
  var shown: String { name.isEmpty ? "Untitled" : name }

  func hash(into hasher: inout Hasher) { hasher.combine(_id) }
}

/// A page's tags and lock.
struct MetaRow: Decodable, Equatable {
  let tags: [String]
  let locked: Bool?
}

/// A page and its meta as `pages:get` answers them.
struct PageRead: Decodable, Equatable {
  let page: PageRow
  let meta: MetaRow?
}

/// When a page was last written and by whom, as `pages:edited` answers: `by` names another member,
/// and is nil for this account's own write.
struct Edited: Decodable, Equatable {
  let at: Double
  let by: String?
}

enum Role: String, Decodable, CaseIterable, Identifiable {
  case owner, editor, viewer

  var id: String { rawValue }

  var label: String {
    switch self {
    case .owner: "Owner"
    case .editor: "Editor"
    case .viewer: "Viewer"
    }
  }

  var rank: Int {
    switch self {
    case .viewer: 0
    case .editor: 1
    case .owner: 2
    }
  }
}

/// A space's member: `user` the principal, `name` how they signed in.
struct MemberRow: Decodable, Equatable, Identifiable {
  let _id: DocumentID<MemberRow>
  let space: SpaceID
  let user: String
  let name: String
  let role: Role

  var id: DocumentID<MemberRow> { _id }
}

enum SpaceKind: String, Decodable {
  case shared
  case `private`
}

struct SpaceRow: Decodable, Equatable {
  let _id: SpaceID
  let kind: SpaceKind
}

/// A space's name row.
struct NameRow: Decodable, Equatable {
  let name: Sealed<String>

  var shown: String { name.or(lockedText) }
}

/// The caller's `people` row as `people:me` answers it; null until the deployment names them.
struct Person: Decodable, Equatable {
  let user: String
  let name: String
}

/// One of the caller's spaces as `spaces:list` and `spaces:get` answer it.
struct SpaceEntry: Decodable, Equatable, Identifiable {
  let member: MemberRow
  let space: SpaceRow
  /// The space's name; null until its name row lands.
  let name: NameRow?
  /// Whether a `readers` row seats the caller in the space, as `spaces:get` answers it; nil in
  /// `spaces:list`'s answer.
  let seated: Bool?

  var id: SpaceID { space._id }
}

/// A page this device opened, as `local/recent:list` answers it.
struct Visit: Decodable, Equatable, Identifiable {
  let page: PageRow
  @ConvexFloat var at: Double

  var id: PageID { page._id }
}

/// A block whose text matched a search, as `blocks:search` answers it.
struct Hit: Decodable, Equatable, Identifiable {
  let _id: DocumentID<BlockRow>
  let space: SpaceID
  let page: PageID
  let text: String

  var id: DocumentID<BlockRow> { _id }
}

/// A comment.
struct CommentRow: Decodable, Equatable, Identifiable {
  let _id: DocumentID<CommentRow>
  @ConvexFloat var _creationTime: Double
  let author: String
  let name: String
  let body: Sealed<String>
  @ConvexFloat var reactions: Double

  var id: DocumentID<CommentRow> { _id }
  var text: String { body.or(lockedText) }
}

/// A block a savepoint kept, at its depth in the page, as `rev:blocks` answers it.
struct SavedBlock: Decodable, Equatable, Identifiable {
  let block: String
  @ConvexFloat var depth: Double
  let type: String
  private let kept: Sealed<Rich>
  private let keptProps: Sealed<[String: JSON]>

  private enum CodingKeys: String, CodingKey {
    case block, depth, type
    case kept = "content"
    case keptProps = "props"
  }

  var id: String { block }
  var content: Rich { kept.or(Rich(text: lockedText, marks: [])) }
  var props: [String: JSON] { keptProps.or([:]) }
}

/// A write of a space's members the deployment refused, as `members:refused` answers it.
struct RefusedMember: Decodable, Equatable {
  let member: DocumentID<MemberRow>
  let revision: Revision
}

/// A page's revision as `rev:list` answers it: a savepoint, or a write the deployment refused.
struct Revision: Decodable, Equatable, Identifiable, Hashable {
  let revId: String
  let origin: String
  let status: String
  @ConvexFloat var createdAt: Double
  let deleted: Bool
  let value: JSON?
  let code: String?
  let data: JSON?

  var id: String { revId }

  var refused: Bool { origin == "rejected" }

  /// Whether it keeps an edit as its person typed it, which was saved as another.
  var replaced: Bool { origin == "replaced" }

  func hash(into hasher: inout Hasher) { hasher.combine(revId) }
}

/// One card of Home's "Not saved": the newest refusal at its place, a row's or a call's, as
/// `rev:unsaved` pages it (docs/spec/mutations/revisions.yaml, Refused).
struct Unsaved: Decodable, Equatable, Identifiable {
  /// What the refusal kept: a row's after-image in its table, or a call alone.
  enum Subject: Equatable {
    case row(table: String, scope: String?)
    case call
  }

  let revId: String
  let subject: Subject
  @ConvexFloat var createdAt: Double
  let code: String?
  let data: JSON?
  /// A row's after-image as its device showed it, absent for a call.
  let value: JSON?
  /// The call it keeps: a call's own, or a replayed write's on its row (demos/notes/lib/refused.ts, callOf).
  let call: Call?
  /// The page it stands for, or the call's own `revId` (docs/spec/mutations/revisions.yaml, Refused).
  let place: String

  struct Call: Decodable, Equatable {
    let path: String
    let args: JSON
  }

  private enum CodingKeys: String, CodingKey {
    case revId, subject, table, scope, path, createdAt, code, data, value, call, place
  }

  init(from decoder: Decoder) throws {
    let held = try decoder.container(keyedBy: CodingKeys.self)
    revId = try held.decode(String.self, forKey: .revId)
    _createdAt = try held.decode(ConvexFloat<Double>.self, forKey: .createdAt)
    code = try held.decodeIfPresent(String.self, forKey: .code)
    data = try held.decodeIfPresent(JSON.self, forKey: .data)
    if try held.decode(String.self, forKey: .subject) == "row" {
      subject = .row(
        table: try held.decode(String.self, forKey: .table),
        scope: try held.decodeIfPresent(String.self, forKey: .scope))
      call = try held.decodeIfPresent(Call.self, forKey: .call)
    } else {
      subject = .call
      call = Call(path: try held.decode(String.self, forKey: .path), args: data?["args"] ?? .null)
    }
    value = try held.decodeIfPresent(JSON.self, forKey: .value)
    place = try held.decode(String.self, forKey: .place)
  }

  /// The page it names, by its place: a refused page's row, a row scoped to its page, or a call
  /// whose place is not its own (demos/notes/lib/refused.ts, unsavedPage).
  var page: String? {
    switch subject {
    case .row(let table, let scope): table == "pages" || scope != nil ? place : nil
    case .call: place == revId ? nil : place
    }
  }

  var id: String { revId }

  /// Its page line under the heading (demos/notes/lib/refused.ts, unsavedContext): the page's name
  /// once `rev:page` answers, `""` while it is out so the card keeps its height, nil otherwise.
  func context(_ read: Live<PageRow?>.State?) -> String? {
    guard self.page != nil else { return nil }
    switch read {
    case .ready(let page?): return page.shown
    case .ready(nil), .failed: return nil
    case .unloaded, nil: return ""
    }
  }

  /// The handler's own code its error carried, else the refusal's (demos/notes/lib/refused.ts, called).
  private var named: String? {
    switch subject {
    case .row: data?["code"]?.shown ?? code
    case .call: data?["failure"]?["data"]?["code"]?.shown ?? code
    }
  }

  /// Why the deployment refused it, in one plain sentence.
  var why: String { Revision.explain(named) }

  /// Whether History holds it: a write of the page row itself (demos/notes/lib/refused.ts, inHistory).
  var inHistory: Bool {
    if case .row("pages", _) = subject { true } else { false }
  }

  /// Its page banner's line (demos/notes/lib/refused.ts, noticeLine).
  var line: String { inHistory ? "\(why) It’s kept in the page’s history." : why }

  /// The text a refused block edit kept, to show and copy, a keystroke's call by the text it typed;
  /// a sealed block's reads locked (demos/notes/lib/refused.ts, keptText).
  var kept: String? {
    if let call {
      guard call.path == "blocks:type", let typed = call.args["text"], typed != .null else {
        return nil
      }
      return typed.string ?? lockedText
    }
    guard case .row("blocks", _) = subject, let content = value?["content"] else { return nil }
    return content["text"]?.string ?? lockedText
  }

  /// The code it shows under Details, where `Sentences.refused` has no sentence for it.
  var unexplained: String? {
    named.flatMap { Sentences.refused[$0] } == nil ? (named ?? "No code") : nil
  }

  /// Its heading, the same in every state (demos/notes/lib/refused.ts, unsavedTitle): a call it
  /// keeps by the arguments its person wrote, any other row by its table alone, never a value it kept.
  var title: String {
    let named =
      if let call { call.path } else if case .row(let table, _) = subject { table } else { "" }
    let what =
      Sentences.called[named]
      ?? Sentences.called[named.split(separator: ":").first.map(String.init) ?? ""]
      ?? Sentences.calledOther
    if case .string(let title)? = call?.args["title"], !title.isEmpty {
      return "Your \(what) “\(title)” wasn’t saved"
    }
    return "Your \(what) wasn’t saved"
  }
}

/// This device's keys as `_embedded/keys:state` answers them. It holds the codes: never log it.
struct KeysState: Decodable, Equatable {
  enum Kind: String, Decodable { case locked, unlocked }

  struct Unverified: Decodable, Equatable {
    enum Kind: String, Decodable { case unpinned, changed }

    let user: String
    let kind: Kind
  }

  let kind: Kind
  let link: String?
  /// The recovery code the device's slot holds for its account: shown until confirmed while
  /// unlocked, and on a locked device whose slot holds one, which unlocks it.
  let recovery: String?
  let fingerprint: String
  /// The members this device has not verified: `unpinned`, a key it has not pinned yet; `changed`,
  /// a space holding an older key of theirs than the one it now reads.
  let unverified: [Unverified]
  /// The text a locked device shows for one of its account's devices to scan, null when unlocked;
  /// absent from a core that does not answer it yet.
  let request: String?
}

/// What `_embedded/keys:invite` answers: the token the application's invite row keeps, and the
/// link the share carried, shown as a code to scan.
struct Invite: Decodable, Equatable {
  let token: String
  let link: String
}

/// What `_embedded/keys:unlock` answers for an invite's text: the audience row it joins and the
/// token the application's invite row is read by. Any other text answers null.
struct Unlocked: Decodable, Equatable {
  let audience: String
  let token: String
}

/// An invite link nobody has joined by yet, as `invites:list` and `invites:get` answer it: `name`
/// is who made it.
struct InviteRow: Decodable, Equatable, Identifiable {
  let _id: DocumentID<InviteRow>
  @ConvexFloat var _creationTime: Double
  let space: SpaceID
  let token: String
  let role: Role
  let name: String
  let joined: String?

  var id: DocumentID<InviteRow> { _id }
}

/// The invite a token names, as `invites:get` answers it: a private space's title is sealed, so
/// null.
struct InviteRead: Decodable, Equatable {
  let invite: InviteRow
  let title: String?
  let member: Bool
}

/// Someone in the space an invite names, as `invites:members` answers them.
struct InvitedMember: Decodable, Equatable, Identifiable {
  let user: String
  let name: String

  var id: String { user }
}

/// One of the account's devices, as `_embedded/keys:devices` lists it.
struct DeviceRow: Decodable, Equatable, Identifiable {
  let device: String
  let name: String
  let current: Bool

  var id: String { device }
}
