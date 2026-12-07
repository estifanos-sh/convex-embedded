import Combine
import Foundation
import Network
import Security
import UIKit
import os

/// The deployment a device replicates with, when it has one.
struct Deployment {
  let url: String
  let clientId: String
}

/// One subscriber of a watch the core shares among every subscription of its query: each answer
/// the core releases to it, whole or as edits, as Convex's SDK hands it on; neither while it loads.
protocol Watching: AnyObject {
  /// Reads `answer` or `edits` on the host's queue and answers what hands it to the subscriber,
  /// which runs on the main thread with the rest of its turn's answers; nil hands nothing.
  /// `unheld` tells the core it holds no answer to land edits over
  /// (docs/spec/queries/watches.yaml, Unheld).
  func publish(_ publication: Publication, unheld: () -> Void) -> (() -> Void)?
}

/// A token source: the ID token the application's provider holds, fresh when `refresh` asks.
typealias TokenSource = (_ refresh: Bool) async throws -> String?

/// A store opened on this device: its core, which runs on a thread the library owns and hands this
/// class each turn's effects, and the one serial queue of this class's host code, which performs
/// them and takes every event that reaches it (sockets, transfers, the application's calls). No
/// state of the class is touched off that queue.
final class Host: CorePerformer, @unchecked Sendable {
  /// The host's label of this device, which its account seals (docs/spec/sync/keys.yaml,
  /// Labeled): the family its model identifier names ("iPhone", "iPad"), a simulator's the one it
  /// simulates, and "Mac" where the identifier names none. Read through `uname`, which no actor
  /// isolates.
  static var label: String {
    var info = utsname()
    uname(&info)
    let machine = withUnsafeBytes(of: &info.machine) {
      String(decoding: $0.prefix { $0 != 0 }, as: UTF8.self)
    }
    let model = ProcessInfo.processInfo.environment["SIMULATOR_MODEL_IDENTIFIER"] ?? machine
    let family = String(model.prefix { $0.isLetter })
    return family.isEmpty || family == "arm" || family == "x" ? "Mac" : family
  }

  enum State {
    case open
    case closed(Error?)
  }

  static let log = Logger(subsystem: "dev.convex.embedded", category: "store")
  private static let launch = Logger(subsystem: "dev.convex.embedded", category: "launch")
  private static let ended = Wire.Failure(code: "EMBEDDED_CLOSED", message: "method called after shutdown began")
  private static let unauthenticated = "unauthenticated"

  let deployment: Deployment?
  let queue = DispatchQueue(label: "dev.convex.embedded.host")
  private var placed: Placed?
  private(set) var core: Core?
  private(set) var state = State.open
  private var answers: [UInt32: (Result<Wire.CoreAnswer, Error>) -> Void] = [:]
  private var writes: Set<UInt32> = []
  private var edges: [NSObjectProtocol] = []
  /// Whether the store let its lease go in the background.
  private var suspended = false
  /// What ends the expiring activity held while the store holds its lease.
  private var held: DispatchSemaphore?
  private var watches: [UInt32: Watching] = [:]
  /// Whether `close` began, which a turn's block on the main thread reads before it hands anything.
  private let shut = Shut()
  /// The landing the core's last `landed` effect named, on the core's thread.
  private var stamp: Int64?
  /// The landing of the last turn whose block the main thread ran, which a mutation names
  /// (docs/spec/fields/base.yaml, Device); the client's, shared with it.
  let handed: Handed
  /// What the application's token provider reads from, nil before it set one or once it cleared it.
  private var source: TokenSource?
  /// The public key the build signed the pack with, nil for an unsigned build.
  private var key: String?
  private var cache: String?
  private var group: String?
  /// The provider the core numbered for this client, which its calls and watches are made as.
  private(set) var provider: UInt32 = 0
  private lazy var sockets = Sockets(device: self)
  private lazy var transfers = Transfers(device: self)
  private let reachability = NWPathMonitor()
  /// Where replication stands, as the core last reported it.
  private var status: Wire.Status?
  /// Where replication stands, each time the core reports it moved; one set hears the last report
  /// first, so none made before it is lost.
  var onStatus: ((Wire.Status) -> Void)? {
    didSet { if let status { onStatus?(status) } }
  }
  /// Where the store's session stands, as the core's `shared` effect last named it, each move
  /// sent on the core's queue.
  let shared = CurrentValueSubject<SessionState, Never>(.closed)
  /// The rooms of the core's `peers` report, nil until it first sent one; the core sends it only
  /// while a reader observes it (docs/spec/sync/peers.yaml, Observed).
  let rooms = CurrentValueSubject<[PeerRoom]?, Never>(nil)
  /// How many readers observe the rooms, on the core's queue.
  private var observers = 0

  private init(deployment: Deployment?, handed: Handed) {
    self.deployment = deployment
    self.handed = handed
  }

  /// Opens the store `store` names and installs the application's functions in its core, its pack
  /// read while the store opens.
  static func open(
    store: EmbeddedStore, deployment: Deployment?, handed: Handed
  ) async throws -> Host {
    Self.mark("open")
    try Core.admit()
    try store.prepare()
    async let placing = Self.map(store)
    let device = Host(deployment: deployment, handed: handed)
    if let deployment, let dial = Core.dial(deployment: deployment.url, client: deployment.clientId) {
      device.run { device.sockets.prime(url: dial.url, client: dial.client) }
    }
    device.cache = store.cache
    device.group = store.keychainAccessGroup
    if FileManager.default.fileExists(atPath: store.key) {
      device.key = try String(contentsOfFile: store.key, encoding: .utf8)
    }
    let key = try Self.key(store.path, group: store.keychainAccessGroup)
    defer { Slot.wipe(key) }
    let opening: Result<Void, Error> = await withCheckedContinuation { continuation in
      Core.open(path: store.path, identity: unauthenticated, key: key, performer: device) { result in
        Self.mark("opened")
        device.queue.async {
          switch result {
          case .success(let core):
            device.core = core
            continuation.resume(returning: .success(()))
          case .failure(let error):
            continuation.resume(returning: .failure(error))
          }
        }
      }
    }
    do {
      try opening.get()
    } catch {
      device.run { device.sockets.closeAll() }
      _ = try? await placing
      throw error
    }
    do {
      device.placed = try await placing
      try await device.start()
    } catch {
      try? await device.close()
      throw error
    }
    try await device.on { device.observe() }
    return device
  }

  /// Lets the store's lease go as the application, or an extension's host, enters the background,
  /// its suspension fencing it, for as long as it stays there, so the process holds no file lock
  /// while suspended; it is taken again as it returns (docs/spec/storage/owner.yaml, Suspended). As
  /// it terminates, the store is fenced before `applicationWillTerminate` returns.
  private func observe() {
    let center = NotificationCenter.default
    let background: (Notification) -> Void = { [weak self] _ in
      guard let self else { return }
      self.run { self.leave() }
    }
    let foreground: (Notification) -> Void = { [weak self] _ in
      guard let self else { return }
      self.run { self.resume() }
    }
    edges = [
      center.addObserver(forName: UIApplication.didEnterBackgroundNotification, object: nil, queue: nil, using: background),
      center.addObserver(forName: .NSExtensionHostDidEnterBackground, object: nil, queue: nil, using: background),
      center.addObserver(forName: UIApplication.willEnterForegroundNotification, object: nil, queue: nil, using: foreground),
      center.addObserver(forName: .NSExtensionHostWillEnterForeground, object: nil, queue: nil, using: foreground),
      center.addObserver(
        forName: UIApplication.willTerminateNotification, object: nil, queue: nil
      ) { [weak self] _ in
        guard let self else { return }
        let fenced = DispatchSemaphore(value: 0)
        self.fence { fenced.signal() }
        fenced.wait()
      },
    ]
    hold()
  }

  /// On the queue: holds background time, under a fresh activity, for as long as the store holds
  /// its lease, so the process is never suspended holding it: the activity's expiry, which comes
  /// before every suspension, lets the lease go even when no background edge came first, as after
  /// a background launch (docs/spec/storage/owner.yaml, Suspended). The activity before it ends,
  /// and its expiry, if it comes late, finds it gone, so a lease is never held under an activity
  /// whose time was called in.
  private func hold() {
    self.held?.signal()
    let held = DispatchSemaphore(value: 0)
    self.held = held
    ProcessInfo.processInfo.performExpiringActivity(withReason: "Convex Embedded holds its store") {
      [weak self] expired in
      guard expired else { return held.wait() }
      guard let self else { return }
      self.run { if self.held === held { self.leave() } }
    }
  }

  /// Fences the store; a suspended one wrote nothing since the fence before its suspension.
  private func fence(_ fenced: @escaping () -> Void) {
    run {
      if self.suspended { return fenced() }
      self.open({ .flush(call: $0) }, answered: { _ in fenced() })
    }
  }

  /// On the queue: lets the store's lease go, its suspension fencing it first, then the activity
  /// that held it.
  private func leave() {
    guard !suspended, let core else { return }
    suspended = true
    let held = self.held
    self.held = nil
    core.suspend { error in
      if let error { Self.log.error("suspend: \(error.localizedDescription, privacy: .public)") }
      held?.signal()
    }
  }

  private func resume() {
    hold()
    guard suspended, let core else { return }
    suspended = false
    core.resume { error in
      if let error { Self.log.error("resume: \(error.localizedDescription, privacy: .public)") }
    }
  }

  static func mark(_ name: String) {
    launch.debug("launch \(name, privacy: .public)")
  }

  private static func map(_ store: EmbeddedStore) async throws -> Placed {
    try await withCheckedThrowingContinuation { continuation in
      Core.map(root: store.root) {
        Self.mark("mapped")
        continuation.resume(with: $0)
      }
    }
  }

  private func start() async throws {
    guard core != nil, let placed else { return }
    let hosted = deployment != nil
    // Given in one turn, in this order and unawaited: the core holds the dial until the install lands.
    let results: [Result<Wire.CoreAnswer, Error>] = await withCheckedContinuation { continuation in
      queue.async {
        var results: [Result<Wire.CoreAnswer, Error>?] = [nil, nil, nil]
        var waiting = hosted ? 3 : 2
        let settle = { (index: Int) -> (Result<Wire.CoreAnswer, Error>) -> Void in
          { result in
            results[index] = result
            waiting -= 1
            if waiting == 0 { continuation.resume(returning: results.compactMap { $0 }) }
          }
        }
        self.open({ .install(call: $0, root: placed.root, files: [], key: self.key, cache: self.cache) }, answered: {
          Self.mark("installed")
          settle(0)($0)
        })
        self.open({ .arrive(call: $0, hosted: hosted) }, answered: settle(1))
        self.give(.jobs(local: hosted))
        if let deployment = self.deployment {
          self.open(
            { call in
              .start(
                call: call,
                options: Wire.RemoteOptions(
                  url: deployment.url, convexClientHeader: deployment.clientId,
                  schemaHash: placed.schema, moduleGraphHash: placed.graph,
                  contractId: Wire.Contract.wire, label: Host.label))
            }, answered: settle(2))
        }
      }
    }
    _ = try results[0].get()
    guard case .provider(let provider) = try results[1].get() else {
      throw Wire.Refused(
        failure: Wire.Failure(code: "EMBEDDED_INVARIANT", message: "the core numbered no provider"))
    }
    try await on { self.provider = provider }
    if deployment != nil {
      reachability.pathUpdateHandler = { [weak self] path in
        self?.queue.async { self?.network(online: path.status == .satisfied) }
      }
      reachability.start(queue: queue)
      if results.count > 2, case .failure(let error) = results[2] {
        Self.log.error("\(String(describing: error), privacy: .public)")
      }
    }
  }

  /// Runs `work` on the queue.
  func run(_ work: @escaping () -> Void) {
    queue.async(execute: work)
  }

  /// Runs `work` on the queue and answers what it returned.
  func on<T>(_ work: @escaping () throws -> T) async throws -> T {
    try await withCheckedThrowingContinuation { continuation in
      queue.async { continuation.resume(with: Result(catching: work)) }
    }
  }

  /// One reader of the rooms begins, or ends, observing them: the core is told when they gain
  /// their first reader and lose their last.
  func report(_ on: Bool) {
    run {
      let was = self.observers > 0
      self.observers = max(0, self.observers + (on ? 1 : -1))
      if was != (self.observers > 0) { self.give(.observe(peers: self.observers > 0, keys: false)) }
    }
  }

  /// Queues `input` for the core's next turn.
  func give(_ input: Wire.CoreInput) {
    numbered(input)
  }

  /// Queues `input` for the core's next turn; the number the core gave it when it opens a call or
  /// a watch, 0 once the store stopped taking inputs.
  @discardableResult
  private func numbered(_ input: Wire.CoreInput) -> UInt32 {
    guard case .open = state, let core else { return 0 }
    do {
      return try core.give([input])
    } catch {
      fail(error)
      return 0
    }
  }

  private func network(online: Bool) {
    guard case .open = state, let core else { return }
    core.network(online: online)
  }

  /// What a call made once the store stopped taking inputs fails with.
  private var refusal: Error {
    if case .closed(let error?) = state { return error }
    return Wire.Refused(failure: Self.ended)
  }

  /// Makes the call `build` makes with the id 0, which the core numbers, `answered` settling once.
  @discardableResult
  func open(
    _ build: (UInt32) -> Wire.CoreInput,
    answered: @escaping (Result<Wire.CoreAnswer, Error>) -> Void
  ) -> UInt32 {
    let input = build(0)
    let call = numbered(input)
    guard call != 0 else {
      if case .call(_, let request) = input, request.kind == .mutation { handed.unmake() }
      answered(.failure(refusal))
      return 0
    }
    answers[call] = answered
    switch input {
    case .commit:
      writes.insert(call)
    case .call(_, let request) where request.kind == .mutation:
      writes.insert(call)
    default: break
    }
    return call
  }

  /// The answer to the call `build` makes; a caller that is cancelled abandons it, and a call not
  /// yet granted never runs.
  func ask(_ build: @escaping (UInt32) -> Wire.CoreInput) async throws -> Wire.CoreAnswer {
    let call = Pending()
    return try await withTaskCancellationHandler {
      try await withCheckedThrowingContinuation { continuation in
        queue.async {
          call.id = self.open(build) { continuation.resume(with: $0) }
        }
      }
    } onCancel: {
      queue.async { if let id = call.id, id != 0 { self.give(.abandon(call: id)) } }
    }
  }

  /// Opens the watch `build` makes with the id 0, which the core numbers, `handler` hearing its
  /// answers.
  func watch(_ handler: Watching, _ build: (UInt32) -> Wire.CoreInput) throws -> UInt32 {
    let watch = numbered(build(0))
    guard watch != 0 else { throw refusal }
    watches[watch] = handler
    return watch
  }

  func unwatch(_ watch: UInt32) {
    watches[watch] = nil
    give(.unwatch(watch: watch))
  }

  /// A call's request: its name, its arguments' encoding, what the store must stand as, and for a
  /// mutation the landing its client was handed when it made it.
  func request(
    _ kind: Wire.CallKind, _ name: String, _ args: [UInt8], landed: Int64?
  ) -> Wire.CallRequest {
    Wire.CallRequest(
      kind: kind, name: name, args: args, stand: stand,
      landed: kind == .mutation ? landed : nil)
  }

  var stand: Wire.Stand { provider == 0 ? .any : .provider(provider: provider) }

  /// Sets the application's token source, none once it cleared it, its identity then the
  /// unauthenticated one: the core admits the identity it names before any call made after it.
  func install(_ source: TokenSource?) async throws {
    _ = try await ask { call in
      self.source = source
      return .auth(call: call, provider: self.provider, source: source != nil, fresh: true)
    }
  }

  func flush() async throws {
    _ = try await ask { .flush(call: $0) }
  }

  func clear() async throws {
    _ = try await ask { .reset(call: $0) }
  }

  /// The core or this host failed: everything waiting on the core is refused with `error`, typed,
  /// and a write `EMBEDDED_COMMIT_INDETERMINATE` (docs/spec/storage/end.md, Unknown).
  func fail(_ error: Error) {
    guard case .open = state else { return }
    let ended =
      error as? Wire.Refused
      ?? Wire.Refused(
        failure: Wire.Failure(
          code: "EMBEDDED_RUNTIME", message: "embedded store ended: \(String(describing: error))"))
    let unknown = Wire.Refused(
      failure: Wire.Failure(code: "EMBEDDED_COMMIT_INDETERMINATE", message: ended.failure.message))
    state = .closed(ended)
    handed.clear()
    let waiting = answers
    let written = writes
    answers = [:]
    writes = []
    for (call, answered) in waiting { answered(.failure(written.contains(call) ? unknown : ended)) }
  }

  /// Closes the store once every write is durable and releases everything the host holds. The
  /// core settles every call in flight as it closes; one still unanswered once it closed fails
  /// `EMBEDDED_CLOSED`. Throws the failure of the store's last sync, after releasing everything.
  func close() async throws {
    let closing: Core? = await withCheckedContinuation { continuation in
      queue.async {
        guard case .open = self.state else { return continuation.resume(returning: nil) }
        self.state = .closed(nil)
        self.shut.close()
        self.handed.clear()
        for edge in self.edges { NotificationCenter.default.removeObserver(edge) }
        self.edges = []
        self.reachability.cancel()
        self.transfers.abort()
        self.sockets.closeAll()
        continuation.resume(returning: self.core)
      }
    }
    guard let closing else { return }
    let failure: Error? = await withCheckedContinuation { continuation in
      closing.close { continuation.resume(returning: $0) }
    }
    await withCheckedContinuation { continuation in
      queue.async {
        self.held?.signal()
        self.held = nil
        let waiting = self.answers
        self.answers = [:]
        self.writes = []
        for answered in waiting.values { answered(.failure(Wire.Refused(failure: Self.ended))) }
        continuation.resume()
      }
    }
    if let failure { throw failure }
  }

  // MARK: CorePerformer, called on the core's thread

  func perform(_ reply: [UInt8]) {
    run {
      do {
        var turn = Turn()
        let stood = self.stamp
        let effects = try Self.effects(reply)
        if effects.contains(where: { if case .fill = $0 { true } else { false } }) {
          Slot.wipe(reply)
        }
        for effect in effects { self.perform(effect, &turn) }
        self.land(turn, moved: self.stamp != stood)
        for settle in turn.settled { settle() }
      } catch {
        self.fail(error)
      }
    }
  }

  /// Hands a turn's answers to their subscribers in one block on the main thread, so every watch
  /// holds its answer before any later main-thread work reads one (docs/spec/queries/watches.yaml,
  /// Transition), unless a mutation the client made is still untaken (Taken): `handed` holds it
  /// then. A block still queued once `close` began hands nothing. The landing the turn stood at is
  /// the one a call names once the block handed it, whether or not it handed an answer. Its
  /// settlements are told once it is queued, so a caller resumed on the main actor runs after it,
  /// and a main thread blocked on one is not needed to settle it (docs/spec/fields/base.yaml,
  /// Device).
  private func land(_ turn: Turn, moved: Bool) {
    guard !turn.landing.isEmpty || moved || turn.took > 0 else { return }
    let shut = self.shut
    let handed = self.handed
    let at = stamp
    DispatchQueue.main.async {
      if !shut.closed {
        for hand in handed.land(at, turn.landing, took: turn.took) { hand() }
      }
    }
  }

  /// The effects a turn released, behind the byte that says whether more is owed and the instant
  /// the core next wakes at.
  private static func effects(_ reply: [UInt8]) throws -> [Wire.CoreEffect] {
    try Wire.Reply.read(reply) { input in
      _ = try input.bool()
      if try input.bool() { _ = try input.f64() }
      var effects: [Wire.CoreEffect] = []
      while !input.done { effects.append(try Wire.readEffect(input)) }
      return effects
    }
  }

  /// Performs one effect of `turn`: a settlement is told once the turn's block is queued.
  private func perform(_ effect: Wire.CoreEffect, _ turn: inout Turn) {
    switch effect {
    case .settle(let call, let answer):
      guard let answered = answers.removeValue(forKey: call) else { return }
      writes.remove(call)
      turn.settled.append {
        if case .failed(let failure) = answer {
          answered(.failure(Wire.Refused(failure: failure)))
        } else {
          answered(.success(answer))
        }
      }
    case .status(let status):
      self.status = status
      onStatus?(status)
    case .publish(_, let subscribers, _, let answer, let edits, let puts, _):
      let publication = Publication(answer, edits, puts)
      for subscriber in subscribers {
        let hand = watches[subscriber]?.publish(publication) { give(.unheld(watch: subscriber)) }
        if let hand { turn.landing.append((subscriber, hand)) }
      }
    case .landed(let at):
      stamp = at
    case .took(let writes):
      turn.took += Int(writes)
    case .ended(let failure):
      Self.log.error("\(failure.message, privacy: .public)")
    case .connect, .send, .close, .auth, .upload, .download, .cancel, .fetch, .slot, .fill, .empty:
      guard case .open = state else { return }
      platform(effect)
    case .trace(let span, let error):
      Self.log.error("\(span, privacy: .public): \(error, privacy: .public)")
    case .share(let link, _):
      Self.share(link)
    case .shared(let open, let links, let refused):
      shared.send(
        open ? .open(links: Int(links), refused: refused.flatMap(PeerRefusal.init(rawValue:))) : .closed)
    case .peers(let report):
      rooms.send(report.rooms.map(PeerRoom.init))
    case .taken, .identity, .holder, .attend, .deposed, .moved, .tick, .migrated, .log, .browse, .keyed,
      .listen, .unlisten, .dial, .transmit, .channel, .unlink, .advertise, .keys:
      return
    }
  }

  private func platform(_ effect: Wire.CoreEffect) {
    switch effect {
    case .connect(let socket, let url, let client):
      Self.mark("connect")
      sockets.connect(socket: socket, url: url, client: client)
    case .send(let socket, let message): sockets.send(socket: socket, message: message)
    case .close(let socket): sockets.close(socket: socket)
    case .auth(let op, _, let refresh): token(op: op, refresh: refresh)
    case .upload(let op, let upload): transfers.upload(op: op, upload: upload)
    case .download(let op, let url, let chunk): transfers.download(op: op, url: url, chunk: chunk)
    case .cancel(let op): transfers.cancel(op: op)
    case .fetch(let op, let request): transfers.fetch(op: op, request: request)
    case .slot(let op, let name, let synced): slot(op: op, name: name, synced: synced)
    case .fill(let op, let name, let secret, let synced): fill(op: op, name: name, secret: secret, synced: synced)
    case .empty(let op, let name, let synced): empty(op: op, name: name, synced: synced)
    default: return
    }
  }

  /// Reads the secret slot `name` off the core's thread, answered `slotted` (docs/spec/sync/keys.yaml,
  /// Slot); the seed read is wiped once the core was given it, and a device gone meanwhile holds
  /// nothing of it.
  private func slot(op: UInt32, name: String, synced: Bool) {
    let group = group
    DispatchQueue.global(qos: .userInitiated).async { [weak self] in
      let input: Wire.CoreInput
      do {
        input = .slotted(op: op, secret: try Slot(group: group, synced: synced).read(name))
      } catch {
        input = .slotted(op: op, failure: Wire.HostFailure(kind: .refused, message: "\(error)"))
      }
      guard let self else { return Self.wipe(input) }
      self.run {
        self.give(input)
        Self.wipe(input)
      }
    }
  }

  /// Writes `secret` to the empty slot `name` off the core's thread, answered `filled`; the seed is
  /// wiped once written.
  private func fill(op: UInt32, name: String, secret: [UInt8], synced: Bool) {
    let group = group
    DispatchQueue.global(qos: .userInitiated).async { [weak self] in
      let input: Wire.CoreInput
      do {
        try Slot(group: group, synced: synced).fill(name, secret)
        input = .filled(op: op)
      } catch {
        input = .filled(op: op, failure: Wire.HostFailure(kind: .refused, message: "\(error)"))
      }
      Slot.wipe(secret)
      self?.run { self?.give(input) }
    }
  }

  /// Removes the slot `name` off the core's thread, answered `emptied`.
  private func empty(op: UInt32, name: String, synced: Bool) {
    let group = group
    DispatchQueue.global(qos: .userInitiated).async { [weak self] in
      let input: Wire.CoreInput
      do {
        try Slot(group: group, synced: synced).empty(name)
        input = .emptied(op: op)
      } catch {
        input = .emptied(op: op, failure: Wire.HostFailure(kind: .refused, message: "\(error)"))
      }
      self?.run { self?.give(input) }
    }
  }

  /// The key of the store at `path`, read from its slot before the open reads any byte
  /// (docs/spec/storage/cipher.md, Key): a slot that reads empty is filled with a key drawn for it
  /// before the store opens, and one the Keychain does not answer (the device not yet unlocked
  /// since it started) refuses the open `EMBEDDED_STORAGE`, writing nothing; an access group the
  /// entitlements do not grant refuses it `EMBEDDED_INVALID_ARGUMENT`, which no retry clears.
  private static func key(_ path: String, group: String?) throws -> [UInt8] {
    let name = Core.storeSlot(path)
    do {
      if let held = try Slot(group: group).read(name) {
        // `cem_open_path` reads 32 bytes from the key, and a Keychain item no fill wrote whole
        // cannot be filled again: its add is a duplicate.
        guard held.count == 32 else {
          Slot.wipe(held)
          throw Slot.Refused(status: errSecDecode)
        }
        return held
      }
      var drawn = [UInt8](repeating: 0, count: 32)
      let status = SecRandomCopyBytes(kSecRandomDefault, drawn.count, &drawn)
      guard status == errSecSuccess else { throw Slot.Refused(status: status) }
      do {
        try Slot(group: group).fill(name, drawn)
      } catch {
        Slot.wipe(drawn)
        throw error
      }
      return drawn
    } catch let refused as Slot.Refused where refused.status == errSecMissingEntitlement {
      throw ClientError.EmbeddedError(msg: "\(refused)", code: .invalidArgument, refusal: nil)
    } catch {
      throw ClientError.EmbeddedError(msg: "\(error)", code: .storage, refusal: nil)
    }
  }

  /// Presents the platform's share sheet carrying the invite link `link` (docs/spec/sync/keys.yaml,
  /// Invited) over the foreground scene's top-most view controller, anchored at its view's centre
  /// where the sheet is a popover (iPad). With no foreground scene it presents nothing and logs
  /// that, never the link, which is a secret as the codes are.
  private static func share(_ link: String) {
    DispatchQueue.main.async {
      let scene = UIApplication.shared.connectedScenes
        .compactMap { $0 as? UIWindowScene }
        .first { $0.activationState == .foregroundActive }
      var top = scene?.windows.first { $0.isKeyWindow }?.rootViewController
      while let presented = top?.presentedViewController { top = presented }
      guard let top else {
        return Self.log.error("keys.share: no foreground window presents an invite's share")
      }
      let item: Any = URL(string: link).map { $0 as Any } ?? link
      let sheet = UIActivityViewController(activityItems: [item], applicationActivities: nil)
      if let popover = sheet.popoverPresentationController {
        popover.sourceView = top.view
        popover.sourceRect = CGRect(x: top.view.bounds.midX, y: top.view.bounds.midY, width: 0, height: 0)
        popover.permittedArrowDirections = []
      }
      top.present(sheet, animated: true)
    }
  }

  /// Zeroes the seed `input` carries, if any, where it lies.
  private static func wipe(_ input: Wire.CoreInput) {
    if case .slotted(_, let secret?, _) = input { Slot.wipe(secret) }
  }

  private func token(op: UInt32, refresh: Bool) {
    let source = source
    Task {
      let input: Wire.CoreInput
      do {
        input = .token(op: op, token: try await source?(refresh))
      } catch {
        input = .token(op: op, failure: Wire.HostFailure(kind: .provider, message: error.localizedDescription))
      }
      self.run { self.give(input) }
    }
  }
}

/// What one turn released: each subscriber's answer, the settlements told once its block is
/// queued, and the mutation calls it took.
private struct Turn {
  var landing: [(UInt32, () -> Void)] = []
  var settled: [() -> Void] = []
  var took = 0
}

/// The landing a client was last handed, and the mutations it made that no turn is known to have
/// taken, behind which the main thread holds every turn's answers (docs/spec/queries/watches.yaml,
/// Taken): landed on the main thread, counted where a call is made.
final class Handed: @unchecked Sendable {
  private let lock = NSLock()
  private var at: Int64?
  private var untaken = 0
  private var behind: [(UInt32, () -> Void)] = []
  private var stood: Int64?

  /// A mutation is made: the landing it names; its turns' answers are held until one takes it.
  func make() -> Int64? {
    lock.lock()
    defer { lock.unlock() }
    untaken += 1
    return at
  }

  /// A mutation made never reached the core: what it held lands on the main thread.
  func unmake() {
    lock.lock()
    untaken -= 1
    let held = untaken == 0 && !behind.isEmpty
    lock.unlock()
    guard held else { return }
    DispatchQueue.main.async {
      for hand in self.release() { hand() }
    }
  }

  /// On the main thread: a turn standing at `landed` that took `took` mutations released `hands`.
  /// What to hand now: every answer held and these, each subscriber's last alone, once no mutation
  /// made is untaken; none before.
  func land(_ landed: Int64?, _ hands: [(UInt32, () -> Void)], took: Int) -> [() -> Void] {
    lock.lock()
    defer { lock.unlock() }
    untaken -= took
    stood = landed
    behind.append(contentsOf: hands)
    return released()
  }

  private func release() -> [() -> Void] {
    lock.lock()
    defer { lock.unlock() }
    return released()
  }

  private func released() -> [() -> Void] {
    guard untaken <= 0 else { return [] }
    at = stood
    var last: [UInt32: Int] = [:]
    for (index, held) in behind.enumerated() { last[held.0] = index }
    let handing = behind.enumerated().compactMap { last[$0.element.0] == $0.offset ? $0.element.1 : nil }
    behind = []
    return handing
  }

  /// The store closed: nothing it held is handed, and no mutation of it is waited on.
  func clear() {
    lock.lock()
    untaken = 0
    behind = []
    lock.unlock()
  }
}

/// Whether a device's `close` began: set on its queue, read on the main thread.
private final class Shut: @unchecked Sendable {
  private let lock = NSLock()
  private var began = false

  var closed: Bool {
    lock.lock()
    defer { lock.unlock() }
    return began
  }

  func close() {
    lock.lock()
    began = true
    lock.unlock()
  }
}

/// A call's id, known once the queue made it, read by its cancellation.
private final class Pending: @unchecked Sendable {
  var id: UInt32?
}
