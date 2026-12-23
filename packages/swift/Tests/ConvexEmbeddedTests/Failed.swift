import Combine
import XCTest

@testable import ConvexEmbedded

/// docs/spec/runtime/swift.yaml, Published, Closed
@MainActor
final class FailedTests: XCTestCase {
  private var held = Set<AnyCancellable>()
  private var heard: [String] = []

  func testFailedOpenEndsInATransition() async {
    let client = client()
    await failure(client)
    await barrier()
    XCTAssertEqual(heard, ["failure", "transition"])
  }

  func testCancelOneOfTwoHandsTheOther() async {
    let client = client()
    let cancelled = client.subscribe(to: "notes:list", yielding: [String].self)
      .sink(receiveCompletion: { [unowned self] _ in heard.append("cancelled") }, receiveValue: { _ in })
    cancelled.cancel()
    await failure(client)
    await barrier()
    XCTAssertEqual(heard, ["failure", "transition"])
  }

  func testCloseDuringStartUpHandsNeitherAndRefusesAfter() async {
    let client = client()
    for _ in 0..<2 {
      client.subscribe(to: "notes:list", yielding: [String].self)
        .sink(receiveCompletion: { [unowned self] _ in heard.append("stopped") }, receiveValue: { _ in })
        .store(in: &held)
    }
    closed(client)
    await barrier()
    XCTAssertEqual(heard, [])
    await failure(client)
    await barrier()
    XCTAssertEqual(heard, ["failure", "transition"])
  }

  func testCloseAfterBothFailuresQueuedHandsNeither() async {
    let taken = Taken()
    let members = (0..<2).map { _ in taken.lifetime.admit(nil) { Stopped(id: $0, lifetime: taken.lifetime) } }
    taken.transitions.sink { [unowned self] in heard.append("transition") }.store(in: &held)
    for member in members { taken.fail { member.finish() } }
    let stopped = taken.lifetime.close()
    await barrier()
    XCTAssertEqual(stopped.count, 2)
    XCTAssertEqual(members.map(\.handed), [false, false])
    XCTAssertEqual(heard, [])
  }

  func testCancelLeavesTheLifetime() {
    let lifetime = Lifetime()
    let cancelled = lifetime.admit(nil) { Stopped(id: $0, lifetime: lifetime) }
    XCTAssertNotNil(lifetime.taken(cancelled.id) {})
    XCTAssertTrue(lifetime.close().isEmpty)
    XCTAssertFalse(cancelled.finish())
  }

  func testARefusedSubscriptionLeavesTheClosedLifetime() {
    let lifetime = Lifetime()
    let before = lifetime.admit(nil) { Stopped(id: $0, lifetime: lifetime) }
    XCTAssertEqual(lifetime.close().count, 1)
    let after = lifetime.admit(nil) { Stopped(id: $0, lifetime: lifetime) }
    XCTAssertTrue(lifetime.close().isEmpty)
    XCTAssertFalse(before.finish())
    XCTAssertTrue(after.finish())
    XCTAssertFalse(after.finish())
  }

  func testAFailureThatHandsNothingPublishesNoTransition() async {
    let client = client()
    client.taken.fail { false }
    await barrier()
    XCTAssertEqual(heard, [])
  }

  func testCancelReleasesTheSubscriber() {
    let lifetime = Lifetime()
    weak var released: Holder<[String]>?
    do {
      let (holder, subscription) = admitted(lifetime, [String].self, demand: .unlimited)
      released = holder
      subscription.cancel()
    }
    XCTAssertNil(released)
  }

  func testCloseReleasesTheSubscriber() {
    let lifetime = Lifetime()
    weak var released: Holder<[String]>?
    do {
      let (holder, _) = admitted(lifetime, [String].self, demand: .unlimited)
      released = holder
    }
    XCTAssertNotNil(released)
    for member in lifetime.close() { member.stop() }
    XCTAssertNil(released)
  }

  func testAFailedOpenReleasesTheSubscriber() async {
    let client = client()
    let failed = expectation(description: "failure")
    weak var released: Holder<[String]>?
    do {
      let holder = Holder<[String]>(demand: .unlimited) { failed.fulfill() }
      released = holder
      client.subscribe(to: "notes:list", yielding: [String].self).receive(subscriber: holder)
    }
    await fulfillment(of: [failed])
    await barrier()
    XCTAssertNil(released)
  }

  func testCloseDiscardsAnOwedValue() async throws {
    let lifetime = Lifetime()
    let (holder, subscription) = admitted(lifetime, [String].self, demand: .none)
    XCTAssertTrue(subscription.show(try JSONEncoder().encode(["a"])))
    for member in lifetime.close() { member.stop() }
    holder.subscription?.request(.unlimited)
    await barrier()
    XCTAssertEqual(holder.values, [])
  }

  func testAKeyedValueIsReleasedWhenItsSubscriptionEnds() {
    for end in ["cancel", "close", "failure"] {
      let lifetime = Lifetime()
      let key = Optimism.Key("notes:get", QueryArgs(encoded: [:]))
      let (_, subscription) = admitted(lifetime, Box.self, demand: .none, key: key)
      XCTAssertTrue(subscription.decoded(node: Node(.string("a")))())
      XCTAssertTrue(subscription.answered)
      XCTAssertNotNil(Box.made, end)
      switch end {
      case "cancel": subscription.cancel()
      case "close": for member in lifetime.close() { member.stop() }
      default: XCTAssertTrue(subscription.finish(.InternalError(msg: "ended")))
      }
      XCTAssertNil(Box.made, end)
      XCTAssertFalse(subscription.decoded(node: Node(.string("b")))())
      XCTAssertNil(Box.made, end)
    }
  }

  func testAValueWhoseDeinitCancelsAnotherSubscriptionDoesNotDeadlock() async {
    let lifetime = Lifetime()
    let (_, other) = admitted(lifetime, [String].self, demand: .none)
    let (_, subscription) = admitted(lifetime, Box.self, demand: .none)
    XCTAssertTrue(subscription.show(Data("\"a\"".utf8)))
    Box.gone = { other.cancel() }
    defer { Box.gone = nil }
    let done = expectation(description: "cancelled")
    Thread.detachNewThread {
      subscription.cancel()
      done.fulfill()
    }
    await fulfillment(of: [done], timeout: 10)
  }

  /// docs/spec/mutations/settlement.yaml, Logged
  func testARefusedWriteIsLogged() {
    func settled(_ outcome: Wire.Outcome, cause: Wire.Cause? = nil) -> Wire.TickEvent {
      .settlement(
        settlement: Wire.Settlement(
          mutationId: "m1", functionName: "pages:add", outcome: outcome, code: "EMBEDDED_REJECTED", cause: cause,
          retainedRevisions: [], hostedMs: 0, rows: 1))
    }
    let events = [
      settled(.applied),
      settled(.rejected, cause: Wire.Cause(code: "PAGE_LOCKED", message: "The page is locked")),
      .pushError(cause: "socket closed"),
      settled(.rejected),
    ]
    XCTAssertEqual(
      events.compactMap(\.refusedWrite),
      [
        RefusedWrite(function: "pages:add", code: "PAGE_LOCKED", reason: "The page is locked", mutationId: "m1"),
        RefusedWrite(function: "pages:add", code: "EMBEDDED_REJECTED", reason: "EMBEDDED_REJECTED", mutationId: "m1"),
      ])
  }

  private func admitted<I: Decodable>(
    _ lifetime: Lifetime, _ type: I.Type, demand: Subscribers.Demand, key: Optimism.Key? = nil
  ) -> (Holder<I>, Subscribed<Holder<I>>) {
    let holder = Holder<I>(demand: demand) {}
    let subscription = lifetime.admit(key.map { ($0, QueryArgs(encoded: [:])) }) {
      Subscribed(holder, id: $0, lifetime: lifetime, optimism: Optimism(lifetime), key: key)
    }
    holder.receive(subscription: subscription)
    return (holder, subscription)
  }

  private func client() -> ConvexClient {
    let directory = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
    let client = ConvexClient(
      deploymentUrl: "", store: .open(path: directory.appendingPathComponent("embedded.store").path, name: "unbundled"))
    client.watchTransitions().sink { [unowned self] in heard.append("transition") }.store(in: &held)
    return client
  }

  private func failure(_ client: ConvexClient) async {
    let failed = expectation(description: "failure")
    client.subscribe(to: "notes:list", yielding: [String].self)
      .sink(
        receiveCompletion: { [unowned self] completion in
          guard case .failure = completion else { return }
          heard.append("failure")
          failed.fulfill()
        },
        receiveValue: { [unowned self] _ in heard.append("value") }
      )
      .store(in: &held)
    await fulfillment(of: [failed])
  }

  /// docs/spec/runtime/swift.yaml, Closed
  private func closed(_ client: ConvexClient) {
    let done = DispatchSemaphore(value: 0)
    Task.detached {
      try? await client.close()
      done.signal()
    }
    done.wait()
  }

  /// docs/spec/runtime/swift.yaml, Handed
  private func barrier() async {
    await withCheckedContinuation { continuation in DispatchQueue.main.async { continuation.resume() } }
  }
}

/// docs/spec/runtime/swift.yaml, Published, Closed
private final class Stopped: Member, @unchecked Sendable {
  let id: UInt64
  private let lifetime: Lifetime
  private(set) var handed = false

  init(id: UInt64, lifetime: Lifetime) {
    self.id = id
    self.lifetime = lifetime
  }

  func finish() -> Bool {
    guard lifetime.taken(id, {}) != nil else { return false }
    handed = true
    return true
  }

  func stop() {}

  var answered: Bool { false }

  func show(_ laid: Data) -> Bool { false }

  func restore() -> Bool { false }
}

/// docs/spec/runtime/swift.yaml, Published, Closed
private final class Holder<Input: Decodable>: Subscriber, @unchecked Sendable {
  typealias Failure = ClientError

  private let demand: Subscribers.Demand
  private let completed: () -> Void
  private(set) var subscription: (any Subscription)?
  private(set) var values: [Input] = []

  init(demand: Subscribers.Demand, completed: @escaping () -> Void) {
    self.demand = demand
    self.completed = completed
  }

  func receive(subscription: any Subscription) {
    self.subscription = subscription
    subscription.request(demand)
  }

  func receive(_ input: Input) -> Subscribers.Demand {
    values.append(input)
    return .none
  }

  func receive(completion: Subscribers.Completion<ClientError>) {
    completed()
  }
}

/// docs/spec/runtime/swift.yaml, Published, Closed
private final class Box: Decodable, @unchecked Sendable {
  nonisolated(unsafe) static weak var made: Box?
  nonisolated(unsafe) static var gone: (() -> Void)?

  init(from decoder: any Decoder) throws {
    _ = try decoder.singleValueContainer().decode(String.self)
    Box.made = self
  }

  deinit {
    Box.gone?()
  }
}
