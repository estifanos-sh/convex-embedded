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
protocol Follower: AnyObject {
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

  /// Where the host stands, changed on its queue alone. `asked` waits on the core's open, and
  /// `fenced` holds the close under way, which a second `close` awaits. A failure keeps the core,
  /// nil when the open had not answered yet, and the activity holding its lease, for `close` to
  /// free (docs/spec/storage/close.md, Settled, Drained).
  // docs/spec/storage/lifecycle.yaml, Host
  enum State {
    case asked
    case open(Core, Hold)
    case ended(Core?, Wire.Refused, DispatchSemaphore?)
    case fenced(Task<Void, Error>)
    case closed(Error?)
  }

  /// An open store's lease: kept, under the expiring activity that holds background time for it,
  /// or let go for the process's suspension (docs/spec/storage/owner.yaml, Suspended).
  enum Hold {
    case kept(DispatchSemaphore)
    case suspended
  }

  static let log = Logger(subsystem: "dev.convex.embedded", category: "store")
  private static let launch = Logger(subsystem: "dev.convex.embedded", category: "launch")
  private static let ended = Wire.Failure(code: "EMBEDDED_CLOSED", message: "method called after shutdown began")
  private static let unauthenticated = "unauthenticated"

  let deployment: Deployment?
  let queue = DispatchQueue(label: "dev.convex.embedded.host")
  private var placed: Placed?
  private(set) var state = State.asked
  private var answers: [UInt32: (Result<Wire.CoreAnswer, Error>) -> Void] = [:]
  private var writes: Set<UInt32> = []
  private var edges: [NSObjectProtocol] = []
  private var watches: [UInt32: Follower] = [:]
  /// Whether the state left `open`, published with that move to the main thread, which a turn's
  /// block reads before it hands anything.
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
  private var store: String?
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

  /// docs/spec/sync/status.yaml, Exported
  private let spans: Spans?

  private init(deployment: Deployment?, handed: Handed, spans: Spans?) {
    self.deployment = deployment
    self.handed = handed
    self.spans = spans
  }

  /// Opens the store `store` names and installs the application's functions in its core, its pack
  /// read while the store opens.
  static func open(
    store: EmbeddedStore, deployment: Deployment?, handed: Handed, exporter: (any SpanExporter)?
  ) async throws -> Host {
    Self.mark("open")
    try Core.admit()
    try store.prepare()
    async let placing = Self.map(store)
    let device = Host(deployment: deployment, handed: handed, spans: exporter.map(Spans.init))
    if let deployment, let dial = Core.dial(deployment: deployment.url, client: deployment.clientId) {
      device.run { device.sockets.prime(url: dial.url, client: dial.client) }
    }
    device.cache = store.cache
    device.group = store.keychainAccessGroup
    device.store = store.path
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
            device.opened(core)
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
  }

  /// On the queue: the core's open answered `core`, which a host that failed meanwhile keeps for
  /// `close` to free.
  private func opened(_ core: Core) {
    if case .ended(_, let refused, let held) = state {
      state = .ended(core, refused, held)
    } else {
      state = .open(core, .kept(activity()))
    }
  }

  /// On the queue: holds background time under a fresh activity for as long as the store holds
  /// its lease, so the process is never suspended holding it: the activity's expiry, which comes
  /// before every suspension, lets the lease go even when no background edge came first, as after
  /// a background launch (docs/spec/storage/owner.yaml, Suspended). An expiry that comes late
  /// finds its activity no longer the state's, so a lease is never held under an activity whose
  /// time was called in.
  private func activity() -> DispatchSemaphore {
    let held = DispatchSemaphore(value: 0)
    ProcessInfo.processInfo.performExpiringActivity(withReason: "Convex Embedded holds its store") {
      [weak self] expired in
      guard expired else { return held.wait() }
      guard let self else { return }
      self.run { self.expire(held) }
    }
    return held
  }

  /// On the queue: the activity `held` expired; the lease it held goes with it.
  private func expire(_ held: DispatchSemaphore) {
    switch state {
    case .open(_, .kept(let kept)) where kept === held:
      leave()
    case .ended(let core, let refused, let kept?) where kept === held:
      state = .ended(core, refused, nil)
      held.signal()
    case .asked, .open, .ended, .fenced, .closed:
      return
    }
  }

  /// Fences the store; a suspended one wrote nothing since the fence before its suspension.
  private func fence(_ fenced: @escaping () -> Void) {
    run {
      if case .open(_, .suspended) = self.state { return fenced() }
      self.open({ .flush(call: $0) }, answered: { _ in fenced() })
    }
  }

  /// On the queue: lets the store's lease go, its suspension fencing it first, then the activity
  /// that held it.
  private func leave() {
    guard case .open(let core, .kept(let held)) = state else { return }
    state = .open(core, .suspended)
    core.suspend { error in
      if let error { Self.log.error("suspend: \(error.localizedDescription, privacy: .public)") }
      held.signal()
    }
  }

  /// On the queue: an open store holds background time under a fresh activity, its lease taken
  /// again if it was let go; a store no longer open holds nothing again.
  private func resume() {
    guard case .open(let core, let hold) = state else { return }
    state = .open(core, .kept(activity()))
    switch hold {
    case .kept(let held):
      held.signal()
    case .suspended:
      core.resume { error in
        if let error { Self.log.error("resume: \(error.localizedDescription, privacy: .public)") }
      }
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
    guard let placed else { return }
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
        if self.spans != nil { self.give(.observe(peers: false, keys: false, spans: true)) }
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
      if was != (self.observers > 0) { self.give(.observe(peers: self.observers > 0, keys: false, spans: self.spans != nil)) }
    }
  }

  /// Queues `input` for the core's next turn.
  func give(_ input: Wire.CoreInput) {
    numbered(input)
  }

  /// Queues `input` for the core's next turn; the number the core gave it when it opens a call or
  /// a watch, none once the store stopped taking inputs.
  @discardableResult
  private func numbered(_ input: Wire.CoreInput) -> UInt32? {
    guard let core else { return nil }
    do {
      return try core.give([input])
    } catch {
      fail(error)
      return nil
    }
  }

  private func network(online: Bool) {
    core?.network(online: online)
  }

  /// The core while the store takes inputs; read on the queue.
  var core: Core? {
    guard case .open(let core, _) = state else { return nil }
    return core
  }

  /// What a call made once the store stopped taking inputs fails with, read off the state:
  /// `EMBEDDED_CLOSED` once a close began, the failure that ended it before that.
  private var refusal: Error {
    if case .ended(_, let refused, _) = state { return refused }
    return Wire.Refused(failure: Self.ended)
  }

  /// Makes the call `build` makes with the id 0, which the core numbers, `answered` settling once.
  @discardableResult
  func open(
    _ build: (UInt32) -> Wire.CoreInput,
    answered: @escaping (Result<Wire.CoreAnswer, Error>) -> Void
  ) -> UInt32? {
    let input = build(0)
    guard let call = numbered(input) else {
      if case .call(_, let request) = input, request.kind == .mutation { handed.unmake() }
      answered(.failure(refusal))
      return nil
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
    let call = Handle()
    return try await withTaskCancellationHandler {
      try await withCheckedThrowingContinuation { continuation in
        queue.async {
          guard let id = self.open(build, answered: { continuation.resume(with: $0) }) else {
            call.state = .refused
            return
          }
          if case .abandoned = call.state { self.give(.abandon(call: id)) }
          call.state = .numbered(id)
        }
      }
    } onCancel: {
      queue.async {
        if case .numbered(let id) = call.state { self.give(.abandon(call: id)) }
        call.state = .abandoned
      }
    }
  }

  /// Opens the watch `build` makes with the id 0, which the core numbers, `handler` hearing its
  /// answers.
  func watch(_ handler: Follower, _ build: (UInt32) -> Wire.CoreInput) throws -> UInt32 {
    guard let watch = numbered(build(0)) else { throw refusal }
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
    let core: Core?
    let held: DispatchSemaphore?
    switch state {
    case .asked:
      core = nil
      held = nil
    case .open(let open, .kept(let kept)):
      core = open
      held = kept
    case .open(let open, .suspended):
      core = open
      held = nil
    case .ended, .fenced, .closed:
      return
    }
    let ended =
      error as? Wire.Refused
      ?? Wire.Refused(
        failure: Wire.Failure(
          code: "EMBEDDED_RUNTIME", message: "embedded store ended: \(String(describing: error))"))
    let unknown = Wire.Refused(
      failure: Wire.Failure(code: "EMBEDDED_COMMIT_INDETERMINATE", message: ended.failure.message))
    state = .ended(core, ended, held)
    shut.close()
    handed.clear()
    let waiting = answers
    let written = writes
    answers = [:]
    writes = []
    for (call, answered) in waiting { answered(.failure(written.contains(call) ? unknown : ended)) }
  }

  /// Closes the store once every write is durable and releases everything the host holds, a
  /// failed store's core included. The core settles every call in flight as it closes; one still
  /// unanswered once it closed fails `EMBEDDED_CLOSED`. Throws the failure of the store's last
  /// sync, after releasing everything; a second close awaits the first and answers as it did
  /// (docs/spec/storage/close.md, Settled).
  func close() async throws {
    let done: Task<Void, Error> = await withCheckedContinuation { continuation in
      queue.async { continuation.resume(returning: self.fenced()) }
    }
    try await done.value
  }

  /// On the queue: the close under way, begun here unless one already was.
  private func fenced() -> Task<Void, Error> {
    let core: Core?
    let held: DispatchSemaphore?
    switch state {
    case .fenced(let done):
      return done
    case .closed(let failure):
      return Task { if let failure { throw failure } }
    case .asked:
      core = nil
      held = nil
    case .open(let open, .kept(let kept)):
      core = open
      held = kept
    case .open(let open, .suspended):
      core = open
      held = nil
    case .ended(let ended, _, let kept):
      core = ended
      held = kept
    }
    shut.close()
    handed.clear()
    for edge in edges { NotificationCenter.default.removeObserver(edge) }
    edges = []
    reachability.cancel()
    transfers.abort()
    sockets.closeAll()
    let done = Task {
      let failure: Error? = await withCheckedContinuation { continuation in
        guard let core else { return continuation.resume(returning: nil) }
        core.close { continuation.resume(returning: $0) }
      }
      await withCheckedContinuation { continuation in
        self.queue.async {
          held?.signal()
          self.state = .closed(failure)
          let waiting = self.answers
          self.answers = [:]
          self.writes = []
          for answered in waiting.values { answered(.failure(Wire.Refused(failure: Self.ended))) }
          continuation.resume()
        }
      }
      if let failure { throw failure }
    }
    state = .fenced(done)
    return done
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
    case .publish(_, let subscribers, _, let answer, let edits, let puts, let owed):
      let publication = Publication(answer, edits, puts)
      for subscriber in subscribers {
        let hand = watches[subscriber]?.publish(publication) { give(.unheld(watch: subscriber)) }
        guard let hand else { continue }
        // docs/spec/queries/watches.yaml, Urls
        let shown: (() -> Void)? = owed.map { owed in { self.run { self.give(.shown(watch: subscriber, owed: owed)) } } }
        turn.landing.append(Hand(subscriber: subscriber, hand: hand, shown: shown))
      }
    case .landed(let at):
      stamp = at
    case .took(let writes):
      turn.took += Int(writes)
    case .ended(let failure):
      Self.log.error("\(failure.message, privacy: .public)")
    case .connect, .send, .close, .auth, .upload, .download, .cancel, .fetch, .slot, .fill, .empty, .mark:
      guard case .open = state else { return }
      platform(effect)
    case .trace(let span, let error):
      Self.log.error("\(span, privacy: .public): \(error, privacy: .public)")
    case .span(let span):
      spans?.span(span)
    case .share(let link, _):
      Self.share(link)
    case .shared(let open, let links, let refused):
      shared.send(
        open ? .open(links: Int(links), refused: refused.flatMap(PeerRefusal.init(rawValue:))) : .closed)
    case .peers(let report):
      rooms.send(report.rooms.map(PeerRoom.init))
    case .taken, .identity, .holder, .attend, .deposed, .moved, .tick, .migrated, .log, .browse, .keyed,
      .listen, .unlisten, .dial, .transmit, .channel, .unlink, .advertise, .keys, .urls:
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
    case .slot(let op, let name, let synced, let count): slot(op: op, name: name, synced: synced, count: count)
    case .fill(let op, let name, let secret, let synced, let count):
      fill(op: op, name: name, secret: secret, synced: synced, count: count)
    case .empty(let op, let name, let synced): empty(op: op, name: name, synced: synced)
    case .mark(let op, let name, let count): mark(op: op, name: name, count: count)
    default: return
    }
  }

  /// Reads the secret slot `name` off the core's thread, answered `slotted` (docs/spec/sync/keys.yaml,
  /// Slot); the seed read is wiped once the core was given it, and a device gone meanwhile holds
  /// nothing of it.
  private func slot(op: UInt32, name: String, synced: Bool, count: UInt32?) {
    let (group, store) = (group, store)
    DispatchQueue.global(qos: .userInitiated).async { [weak self] in
      let input: Wire.CoreInput
      do {
        let slot = Slot(group: group, synced: synced, store: store)
        input = .slotted(op: op, secret: try count.map { try slot.device(name, count: $0) } ?? slot.read(name))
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
  private func fill(op: UInt32, name: String, secret: [UInt8], synced: Bool, count: UInt32?) {
    let (group, store) = (group, store)
    DispatchQueue.global(qos: .userInitiated).async { [weak self] in
      let input: Wire.CoreInput
      do {
        try Slot(group: group, synced: synced, store: store).fill(name, secret, count: count)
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
    let (group, store) = (group, store)
    DispatchQueue.global(qos: .userInitiated).async { [weak self] in
      let input: Wire.CoreInput
      do {
        try Slot(group: group, synced: synced, store: store).empty(name)
        input = .emptied(op: op)
      } catch {
        input = .emptied(op: op, failure: Wire.HostFailure(kind: .refused, message: "\(error)"))
      }
      self?.run { self?.give(input) }
    }
  }

  /// docs/spec/storage/durability.md, Marker
  private func mark(op: UInt32, name: String, count: UInt32) {
    let store = store
    DispatchQueue.global(qos: .userInitiated).async { [weak self] in
      let input: Wire.CoreInput
      do {
        try Slot(store: store).mark(name, count)
        input = .marked(op: op)
      } catch {
        input = .marked(op: op, failure: Wire.HostFailure(kind: .refused, message: "\(error)"))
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
  var landing: [Hand] = []
  var settled: [() -> Void] = []
  var took = 0
}

/// docs/spec/queries/watches.yaml, Urls
struct Hand {
  let subscriber: UInt32
  let hand: () -> Void
  let shown: (() -> Void)?
}

/// The landing a client was last handed, and the mutations it made that no turn is known to have
/// taken, behind which the main thread holds every turn's answers (docs/spec/queries/watches.yaml,
/// Taken): landed on the main thread, counted where a call is made.
final class Handed: @unchecked Sendable {
  private let lock = NSLock()
  private var at: Int64?
  private var untaken = 0
  private var behind: [Hand] = []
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
  func land(_ landed: Int64?, _ hands: [Hand], took: Int) -> [() -> Void] {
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
    for (index, held) in behind.enumerated() { last[held.subscriber] = index }
    let handing = behind.enumerated().compactMap { last[$0.element.subscriber] == $0.offset ? $0.element.hand : nil }
    let shown = behind.compactMap(\.shown)
    behind = []
    return handing + shown
  }

  /// The store closed: nothing it held is handed, and no mutation of it is waited on.
  func clear() {
    lock.lock()
    untaken = 0
    behind = []
    lock.unlock()
  }
}

/// Whether a device's state left `open`, failed or closing: set on its queue with that move, read
/// on the main thread.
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

/// A call as its cancellation finds it, on the host's queue: not yet made, abandoned by a caller
/// cancelled before it was, refused, or numbered by the core.
private final class Handle: @unchecked Sendable {
  // docs/spec/storage/lifecycle.yaml, Call
  enum State {
    case unnumbered
    case abandoned
    case refused
    case numbered(UInt32)
  }

  var state = State.unnumbered
}
