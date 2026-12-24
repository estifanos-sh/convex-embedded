import Combine
import Foundation
import Security
import UIKit
import os

/// docs/spec/runtime/swift.yaml, Routed
struct Deployment {
  let url: String
  let clientId: String
}

/// docs/spec/runtime/swift.yaml, Followed
protocol Follower: AnyObject {
  /// docs/spec/queries/watches.yaml, Unheld; docs/spec/runtime/swift.yaml, Followed, Handed
  func publish(_ publication: Publication, unheld: () -> Void) -> (() -> Bool)?
}

/// docs/spec/runtime/swift.yaml, Authed
typealias TokenSource = (_ refresh: Bool) async throws -> String?

/// docs/spec/runtime/swift.yaml, Queued
final class Host: CorePerformer, Owner, @unchecked Sendable {
  /// docs/spec/sync/keys.yaml, Labeled; docs/spec/runtime/swift.yaml, Sheet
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

  /// docs/spec/storage/lifecycle.yaml, Host; docs/spec/storage/close.md, Settled, Drained
  // docs/spec/storage/lifecycle.yaml, Host
  enum State {
    case asked
    case open(Core, Hold)
    case ended(Core?, Wire.Refused, DispatchSemaphore?)
    case fenced(Task<Void, Error>)
    case closed(Error?)
  }

  /// docs/spec/storage/owner.yaml, Suspended; docs/spec/runtime/swift.yaml, Leased
  enum Hold {
    case kept(DispatchSemaphore)
    case suspended
  }

  static let log = Logger(subsystem: "dev.convex.embedded", category: "store")
  private static let ended = Wire.Failure(code: "EMBEDDED_CLOSED", message: "method called after shutdown began")
  private static let unauthenticated = "unauthenticated"
  /// docs/spec/runtime/swift.yaml, Uploaded
  private static let uploads = "/__convex_embedded/upload/"

  let deployment: Deployment?
  let queue = DispatchQueue(label: "dev.convex.embedded.host")
  private var placed: Placed?
  private(set) var state = State.asked
  private var answers: [UInt32: (Result<Wire.CoreAnswer, Error>) -> Void] = [:]
  private var writes: Set<UInt32> = []
  /// docs/spec/mutations/optimistic.yaml, Native; docs/spec/runtime/swift.yaml, Optimistic
  private var laid: [UInt32: Optimism.Update] = [:]
  private var edges: [NSObjectProtocol] = []
  private var watches: [UInt32: Follower] = [:]
  /// docs/spec/runtime/swift.yaml, Handed
  private let shut = Shut()
  /// docs/spec/runtime/swift.yaml, Handed
  private var stamp: Int64?
  /// docs/spec/runtime/kernel.yaml, Acked
  private var told: Int64?
  /// docs/spec/fields/base.yaml, Device; docs/spec/runtime/swift.yaml, Handed
  let taken: Taken
  /// docs/spec/runtime/swift.yaml, Authed
  private var source: Installed?
  /// docs/spec/sync/auth/switch.yaml, Refused
  private var reporting: Installed?
  /// docs/spec/runtime/calls.yaml, Install
  private var key: String?
  private var cache: String?
  /// docs/spec/runtime/swift.yaml, Authed
  private(set) var provider: UInt32?
  private let group: String?
  private let store: String
  private lazy var platform = Platform(owner: self, group: group, store: store)
  /// docs/spec/sync/status.yaml, Derived
  private var status: Wire.Status?
  /// docs/spec/sync/status.yaml, Hosts
  var onStatus: ((Wire.Status) -> Void)? {
    didSet { if let status { onStatus?(status) } }
  }
  /// docs/spec/runtime/client.yaml, Sides; docs/spec/runtime/swift.yaml, Failed
  var onEnded: ((Wire.Refused) -> Void)? {
    didSet { if case .ended(_, let refused, _) = state { onEnded?(refused) } }
  }
  /// docs/spec/sync/peers.yaml, Observed; docs/spec/runtime/swift.yaml, Rooms
  let peers = CurrentValueSubject<PeersState?, Never>(nil)
  private var reported = Reported()
  /// docs/spec/runtime/swift.yaml, Rooms
  private var observers = 0

  /// docs/spec/sync/status.yaml, Exported
  private let spans: Spans?

  private init(deployment: Deployment?, taken: Taken, spans: Spans?, group: String?, store: String) {
    self.deployment = deployment
    self.group = group
    self.store = store
    self.taken = taken
    self.spans = spans
  }

  /// docs/spec/runtime/swift.yaml, Queued
  static func open(
    store: EmbeddedStore, deployment: Deployment?, taken: Taken, exporter: (any SpanExporter)?
  ) async throws -> Host {
    Platform.mark("open")
    try Core.admit()
    try store.prepare()
    async let placing = Self.map(store)
    let device = Host(
      deployment: deployment, taken: taken, spans: exporter.map(Spans.init),
      group: store.keychainAccessGroup, store: store.path)
    if let deployment, let dial = Core.dial(deployment: deployment.url, client: deployment.clientId) {
      device.run { device.platform.sockets.prime(url: dial.url, client: dial.client) }
    }
    device.cache = store.cache
    if FileManager.default.fileExists(atPath: store.key) {
      device.key = try String(contentsOfFile: store.key, encoding: .utf8)
    }
    let key = try Self.key(store.name, group: store.keychainAccessGroup)
    defer { Slot.wipe(key) }
    let opening: Result<Void, Error> = await withCheckedContinuation { continuation in
      Core.open(path: store.path, name: store.name, identity: unauthenticated, key: key, performer: device) { result in
        Platform.mark("opened")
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
      device.run { device.platform.close() }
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

  /// docs/spec/storage/owner.yaml, Suspended; docs/spec/runtime/swift.yaml, Leased; docs/spec/search/vector.yaml, Pressure;
  /// docs/spec/runtime/calls.yaml, Visible
  private func observe() {
    let center = NotificationCenter.default
    let background: @Sendable (Notification) -> Void = { [weak self] _ in
      guard let self else { return }
      self.run {
        self.show(false)
        self.leave()
      }
    }
    let foreground: @Sendable (Notification) -> Void = { [weak self] _ in
      guard let self else { return }
      self.run {
        self.resume()
        self.show(true)
      }
    }
    let pressed: @Sendable (Notification) -> Void = { [weak self] _ in
      guard let self else { return }
      self.run { self.give(.pressed) }
    }
    edges = [
      center.addObserver(forName: UIApplication.didEnterBackgroundNotification, object: nil, queue: nil, using: background),
      center.addObserver(forName: .NSExtensionHostDidEnterBackground, object: nil, queue: nil, using: background),
      center.addObserver(forName: UIApplication.willEnterForegroundNotification, object: nil, queue: nil, using: foreground),
      center.addObserver(forName: .NSExtensionHostWillEnterForeground, object: nil, queue: nil, using: foreground),
      center.addObserver(forName: UIApplication.didReceiveMemoryWarningNotification, object: nil, queue: nil, using: pressed),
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

  /// docs/spec/runtime/swift.yaml, Failed
  private func opened(_ core: Core) {
    if case .ended(_, let refused, let held) = state {
      state = .ended(core, refused, held)
    } else {
      state = .open(core, .kept(activity()))
    }
  }

  /// docs/spec/storage/owner.yaml, Suspended; docs/spec/runtime/swift.yaml, Leased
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

  /// docs/spec/runtime/swift.yaml, Leased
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

  /// docs/spec/runtime/swift.yaml, Leased
  private func fence(_ fenced: @escaping () -> Void) {
    run {
      if case .open(_, .suspended) = self.state { return fenced() }
      self.open({ .flush(call: $0) }, answered: { _ in fenced() })
    }
  }

  /// docs/spec/runtime/calls.yaml, Visible
  private func show(_ visible: Bool) {
    guard let provider else { return }
    give(.visibility(provider: provider, visible: visible))
  }

  /// docs/spec/runtime/swift.yaml, Leased
  private func leave() {
    guard case .open(let core, .kept(let held)) = state else { return }
    state = .open(core, .suspended)
    core.suspend { error in
      if let error { Self.fault("suspend", error) }
      held.signal()
    }
  }

  /// docs/spec/runtime/swift.yaml, Leased
  private func resume() {
    guard case .open(let core, let hold) = state else { return }
    state = .open(core, .kept(activity()))
    switch hold {
    case .kept(let held):
      held.signal()
    case .suspended:
      core.resume { error in
        if let error { Self.fault("resume", error) }
      }
    }
  }

  private static func map(_ store: EmbeddedStore) async throws -> Placed {
    try await withCheckedThrowingContinuation { continuation in
      Core.map(root: store.root) {
        Platform.mark("mapped")
        continuation.resume(with: $0)
      }
    }
  }

  private func start() async throws {
    guard let placed else { return }
    let hosted = deployment != nil
    // docs/spec/runtime/swift.yaml, Queued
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
          Platform.mark("installed")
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
      platform.watch()
      if results.count > 2, case .failure(let error) = results[2] {
        Self.fault("replication.start", error)
      }
    }
  }

  /// docs/spec/runtime/swift.yaml, Queued
  func on<T>(_ work: @escaping () throws -> T) async throws -> T {
    try await withCheckedThrowingContinuation { continuation in
      queue.async { continuation.resume(with: Result(catching: work)) }
    }
  }

  /// docs/spec/sync/peers.yaml, Observed; docs/spec/runtime/swift.yaml, Rooms
  func report(_ on: Bool) {
    run {
      let was = self.observers > 0
      self.observers = max(0, self.observers + (on ? 1 : -1))
      if was != (self.observers > 0) { self.give(.observe(peers: self.observers > 0, keys: false, spans: self.spans != nil)) }
    }
  }

  /// docs/spec/runtime/swift.yaml, Queued
  func give(_ input: Wire.CoreInput) {
    numbered(input)
  }

  /// docs/spec/runtime/swift.yaml, Abandoned
  @discardableResult
  private func numbered(_ input: Wire.CoreInput) -> UInt32? {
    guard let core else { return nil }
    do {
      if let provider, let landed = taken.applied(), landed != told {
        told = landed
        _ = try core.give([.applied(provider: provider, landed: landed)])
      }
      return try core.give([input])
    } catch {
      fail(error)
      return nil
    }
  }

  /// docs/spec/runtime/swift.yaml, Queued
  var core: Core? {
    guard case .open(let core, _) = state else { return nil }
    return core
  }

  /// docs/spec/runtime/swift.yaml, Abandoned
  private var refusal: Error {
    if case .ended(_, let refused, _) = state { return refused }
    return Wire.Refused(failure: Self.ended)
  }

  /// docs/spec/runtime/swift.yaml, Abandoned
  @discardableResult
  func open(
    _ build: (UInt32) -> Wire.CoreInput,
    laid update: Optimism.Update? = nil,
    answered: @escaping (Result<Wire.CoreAnswer, Error>) -> Void
  ) -> UInt32? {
    let input = build(0)
    guard let call = numbered(input) else {
      if case .call(_, let request) = input, request.kind == .mutation { taken.unmake() }
      if let update { relay([Optimism.Settled(update: update, answered: false)]) }
      answered(.failure(refusal))
      return nil
    }
    answers[call] = answered
    if let update { laid[call] = update }
    switch input {
    case .commit:
      writes.insert(call)
    case .call(_, let request) where request.kind == .mutation:
      writes.insert(call)
    default: break
    }
    return call
  }

  /// docs/spec/runtime/swift.yaml, Abandoned
  func ask(
    laid update: Optimism.Update? = nil, _ build: @escaping (UInt32) -> Wire.CoreInput
  ) async throws -> Wire.CoreAnswer {
    let call = Handle()
    return try await withTaskCancellationHandler {
      try await withCheckedThrowingContinuation { continuation in
        queue.async {
          guard let id = self.open(build, laid: update, answered: { continuation.resume(with: $0) }) else {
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

  /// docs/spec/runtime/swift.yaml, Abandoned, Followed
  func watch(_ handler: Follower, _ build: (UInt32) -> Wire.CoreInput) throws -> UInt32 {
    guard let watch = numbered(build(0)) else { throw refusal }
    watches[watch] = handler
    return watch
  }

  func unwatch(_ watch: UInt32) {
    watches[watch] = nil
    give(.unwatch(watch: watch))
  }

  /// docs/spec/runtime/calls.yaml, Request
  func request(
    _ kind: Wire.CallKind, _ name: String, _ args: [UInt8], landed: Int64?
  ) -> Wire.CallRequest {
    Wire.CallRequest(
      kind: kind, name: name, args: args, stand: stand,
      landed: kind == .mutation ? landed : nil)
  }

  var stand: Wire.Stand { provider.map { .provider(provider: $0) } ?? .any }

  /// docs/spec/runtime/swift.yaml, Authed
  func install(_ source: TokenSource?) async throws {
    let installed = source.map(Installed.init)
    _ = try await withCheckedThrowingContinuation { continuation in
      queue.async {
        self.source = installed
        self.reporting = nil
        self.open(self.auth) { answer in
          if case .success = answer, self.source === installed { self.reporting = installed }
          continuation.resume(with: answer)
        }
      }
    }
  }

  private func auth(_ call: UInt32) -> Wire.CoreInput {
    .auth(call: call, provider: provider ?? 0, source: source != nil, fresh: true)
  }

  /// docs/spec/sync/auth/switch.yaml, Refused
  private func signedOut() {
    guard let reporting, reporting === source else { return }
    source = nil
    self.reporting = nil
    open(auth) { _ in }
  }

  private final class Installed: @unchecked Sendable {
    let token: TokenSource
    init(_ token: @escaping TokenSource) { self.token = token }
  }

  /// docs/spec/storage/close.md, Flush, Inputs
  func flush() async throws {
    _ = try await ask { .flush(call: $0) }
  }

  /// docs/spec/storage/close.md, Inputs
  func clear() async throws {
    _ = try await ask { .reset(call: $0) }
  }

  /// docs/spec/runtime/swift.yaml, Uploaded
  func upload(_ data: Data, to url: String, contentType: String) async throws -> String {
    let path = URL(string: url)?.path ?? ""
    guard path.hasPrefix(Self.uploads) else {
      throw Wire.Refused(
        failure: Wire.Failure(
          code: "EMBEDDED_INVALID_ARGUMENT", message: "Embedded upload URL is not local to this runtime."))
    }
    let token = String(path.dropFirst(Self.uploads.count))
    guard case .transfer(let stage?) = try await ask({ .stage(call: $0, url: token) }) else {
      throw Wire.Refused(failure: Wire.Failure(code: "EMBEDDED_INVARIANT", message: "the core answered another call"))
    }
    do {
      try await on {
        guard let core = self.core else { throw self.refusal }
        for at in stride(from: 0, to: data.count, by: Int(stage.chunk)) {
          try core.append(op: stage.op, piece: data.subdata(in: at..<min(at + Int(stage.chunk), data.count)))
        }
      }
    } catch {
      run { self.give(.release(op: stage.op)) }
      throw error
    }
    let storageId = Values.mint("_storage")
    let now = Int64((Date().timeIntervalSince1970 * 1000).rounded())
    _ = try await ask {
      .write(
        call: $0, op: stage.op,
        input: Wire.FileStoreInput(
          storageId: storageId, contentType: contentType, createdTime: now, updatedTime: now))
    }
    return storageId
  }

  /// docs/spec/storage/end.md, Unknown; docs/spec/runtime/swift.yaml, Failed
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
    taken.clear()
    unlaid()
    let waiting = answers
    let written = writes
    answers = [:]
    writes = []
    for (call, answered) in waiting { answered(.failure(written.contains(call) ? unknown : ended)) }
    onEnded?(ended)
  }

  /// docs/spec/storage/close.md, Settled; docs/spec/runtime/swift.yaml, Closed
  func close() async throws {
    let done: Task<Void, Error> = await withCheckedContinuation { continuation in
      queue.async { continuation.resume(returning: self.fenced()) }
    }
    try await done.value
  }

  /// docs/spec/runtime/swift.yaml, Closed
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
    taken.clear()
    for edge in edges { NotificationCenter.default.removeObserver(edge) }
    edges = []
    platform.close()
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
          self.unlaid()
          for answered in waiting.values { answered(.failure(Wire.Refused(failure: Self.ended))) }
          continuation.resume()
        }
      }
      if let failure { throw failure }
    }
    state = .fenced(done)
    return done
  }

  // docs/spec/runtime/swift.yaml, Reached

  func perform(_ reply: [UInt8]) {
    run {
      do {
        var turn = Turn()
        let stood = self.stamp
        let effects = try Platform.effects(reply)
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

  /// docs/spec/queries/watches.yaml, Transition, Taken; docs/spec/fields/base.yaml, Device; docs/spec/runtime/swift.yaml, Handed
  private func land(_ turn: Turn, moved: Bool) {
    guard !turn.landing.isEmpty || moved || turn.took > 0 || !turn.laid.isEmpty else { return }
    let shut = self.shut
    let taken = self.taken
    let at = stamp
    DispatchQueue.main.async {
      if shut.closed { taken.settle(turn.laid) } else { taken.land(at, turn.landing, took: turn.took, settled: turn.laid) }
    }
  }

  /// docs/spec/mutations/optimistic.yaml, Native; docs/spec/runtime/swift.yaml, Optimistic
  private func relay(_ settled: [Optimism.Settled]) {
    let taken = self.taken
    DispatchQueue.main.async { taken.settle(settled) }
  }

  /// docs/spec/mutations/optimistic.yaml, Native; docs/spec/runtime/swift.yaml, Optimistic
  private func unlaid() {
    let dropped = laid.values.map { Optimism.Settled(update: $0, answered: false) }
    laid = [:]
    if !dropped.isEmpty { relay(dropped) }
  }

  /// docs/spec/runtime/swift.yaml, Handed
  private func perform(_ effect: Wire.CoreEffect, _ turn: inout Turn) {
    switch effect {
    case .settle(let call, let answer):
      if let update = laid.removeValue(forKey: call) {
        let returned = if case .returned = answer { true } else { false }
        turn.laid.append(Optimism.Settled(update: update, answered: returned))
      }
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
      turn.took += writes
    case .ended(let failure):
      // docs/spec/runtime/calls.yaml, Ended
      fail(Wire.Refused(failure: failure))
    case .terminal(let failure):
      Self.fault("replication.ended", failure.code, failure.message)
    case .connect, .send, .close, .auth, .upload, .download, .cancel, .fetch, .slot, .fill, .empty, .mark:
      guard case .open = state else { return }
      platform(effect)
    case .trace(let span, let failure):
      Self.fault(span, failure.code, failure.message)
    case .span(let span):
      spans?.span(span)
    case .share(let link, _):
      Self.share(link)
    case .peers(let report):
      if let next = reported.take(report), peers.value != next { peers.send(next) }
    case .identity(_, let reported):
      switch reported {
      case .signed(authenticated: false): signedOut()
      case .signed, .account(waits: false): return
      // docs/spec/storage/owner.yaml, Lease
      case .account(waits: true):
        fail(
          Wire.Refused(
            failure: Wire.Failure(
              code: "EMBEDDED_INVARIANT", message: "the core reported an account wait to a store's only client")))
      }
    case .tick(let tick):
      for write in tick.events.compactMap(\.refusedWrite) {
        Self.log.error(
          "[CONVEX M(\(write.function, privacy: .public))] \(write.code, privacy: .public): \(write.reason, privacy: .private) (mutation \(write.mutationId, privacy: .public))")
      }
    case .taken, .holder, .attend, .deposed, .moved, .migrated, .log, .browse, .keyed,
      .listen, .unlisten, .dial, .transmit, .channel, .unlink, .advertise, .keys, .urls:
      return
    }
  }

  /// docs/spec/mutations/settlement.yaml, Logged
  static func fault(_ span: String, _ code: String?, _ message: String) {
    log.error("\(span, privacy: .public): \(code ?? "", privacy: .public) \(message, privacy: .private)")
  }

  /// docs/spec/mutations/settlement.yaml, Logged
  static func fault(_ span: String, _ error: Error) {
    switch error {
    case let refused as Wire.Refused: fault(span, refused.failure.code, refused.failure.message)
    case ClientError.ConvexError(let data): fault(span, EmbeddedErrorCode(data: data)?.rawValue, data)
    default: fault(span, "\(type(of: error))", String(describing: error))
    }
  }

  private func platform(_ effect: Wire.CoreEffect) {
    if case .auth(let op, _, let refresh) = effect { return token(op: op, refresh: refresh) }
    platform.perform(effect)
  }

  /// docs/spec/storage/cipher.md, Key; docs/spec/runtime/swift.yaml, Keychain
  private static func key(_ name: String, group: String?) throws -> [UInt8] {
    do {
      return try Platform.key(name, group: group)
    } catch let refused as Slot.Refused where refused.status == errSecMissingEntitlement {
      throw ConvexClient.coded("EMBEDDED_INVALID_ARGUMENT", "\(refused)")
    } catch {
      throw ConvexClient.coded("EMBEDDED_STORAGE", "\(error)")
    }
  }

  /// docs/spec/sync/keys.yaml, Invited; docs/spec/runtime/swift.yaml, Sheet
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

  private func token(op: UInt32, refresh: Bool) {
    let source = source
    Task {
      let input: Wire.CoreInput
      do {
        input = .token(op: op, token: try await source?.token(refresh))
      } catch {
        input = .token(op: op, failure: Wire.HostFailure(kind: .provider, message: error.localizedDescription))
      }
      self.run { self.give(input) }
    }
  }
}

/// docs/spec/mutations/settlement.yaml, Logged
struct RefusedWrite: Equatable {
  let function: String
  let code: String
  let reason: String
  let mutationId: String
}

extension Wire.TickEvent {
  var refusedWrite: RefusedWrite? {
    switch self {
    case .settlement(let settlement):
      guard settlement.outcome == .rejected else { return nil }
      let code = settlement.cause?.code ?? settlement.code ?? "EMBEDDED_REJECTED"
      // docs/spec/fields/sealed.yaml, Quoted
      return RefusedWrite(
        function: settlement.functionName, code: code, reason: settlement.cause?.message ?? code,
        mutationId: settlement.mutationId)
    case .result, .refusal, .revision, .diagnostic, .pushError:
      return nil
    }
  }
}

/// docs/spec/runtime/swift.yaml, Handed
private struct Turn {
  var landing: [Hand] = []
  var settled: [() -> Void] = []
  var took: UInt32 = 0
  /// docs/spec/mutations/optimistic.yaml, Native
  var laid: [Optimism.Settled] = []
}

/// docs/spec/runtime/swift.yaml, Handed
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

/// docs/spec/runtime/swift.yaml, Abandoned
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
