import Foundation

/// docs/spec/runtime/swift.yaml, Unbounded
let unbounded = TimeInterval(Int32.max)

/// docs/spec/runtime/swift.yaml, Unbounded
func unboundedConfiguration() -> URLSessionConfiguration {
  let configuration = URLSessionConfiguration.ephemeral
  configuration.urlCache = nil
  configuration.httpCookieStorage = nil
  configuration.httpShouldSetCookies = false
  configuration.httpCookieAcceptPolicy = .never
  configuration.timeoutIntervalForRequest = unbounded
  configuration.timeoutIntervalForResource = unbounded
  return configuration
}

/// docs/spec/runtime/swift.yaml, Socket
final class Sockets {
  /// docs/spec/sync/driver.yaml, Early; docs/spec/runtime/swift.yaml, Socket
  private enum State {
    case idle
    case primed(Line)
    case held(Line)
    case down
  }

  private unowned let owner: any Owner
  private var state = State.idle

  init(owner: any Owner) {
    self.owner = owner
  }

  /// docs/spec/sync/driver.yaml, Early
  func prime(url: String, client: String) {
    guard case .idle = state, let request = Self.request(url, client) else { return }
    let made = Line(link: .primed, request: request, sockets: self)
    state = .primed(made)
    made.task.resume()
  }

  func connect(socket: UInt32, url: String, client: String) {
    let was = state
    state = .down
    switch was {
    case .held(let line):
      drop(line, code: .normalClosure, reason: nil)
    case .primed(let primed):
      if primed.request.url?.absoluteString == url, primed.request.value(forHTTPHeaderField: Self.header) == client {
        switch primed.link {
        case .primed:
          primed.link = .dialed(socket)
          state = .held(primed)
          return
        case .accepted:
          primed.link = .dialed(socket)
          state = .held(primed)
          open(primed)
          return
        case .dialed, .open, .dropped:
          break
        }
      }
      drop(primed, code: .normalClosure, reason: nil)
    case .idle, .down:
      break
    }
    guard let request = Self.request(url, client) else {
      return owner.give(
        .connected(socket: socket, failure: Wire.HostFailure(kind: .network, message: "The websocket URL is invalid.")))
    }
    let made = Line(link: .dialed(socket), request: request, sockets: self)
    state = .held(made)
    made.task.resume()
  }

  private static let header = "Convex-Client"

  private static func request(_ url: String, _ client: String) -> URLRequest? {
    guard let target = URL(string: url) else { return nil }
    var request = URLRequest(url: target)
    request.timeoutInterval = unbounded
    request.setValue(client, forHTTPHeaderField: header)
    return request
  }

  /// docs/spec/runtime/swift.yaml, Socket
  private func held(_ socket: UInt32) -> Line? {
    guard case .held(let line) = state, line.link.socket == socket else { return nil }
    return line
  }

  /// docs/spec/runtime/swift.yaml, Socket
  func send(socket: UInt32, message: String) {
    guard let held = self.held(socket) else { return }
    guard case .open = held.link else {
      gone(held, "FailedToSendMessage: websocket is not connected")
      return drop(held, code: .normalClosure, reason: nil)
    }
    held.task.send(.string(message)) { [weak self] error in
      guard let error, let self else { return }
      self.end(held, "FailedToSendMessage: \(error.localizedDescription)")
    }
  }

  func close(socket: UInt32) {
    guard let held = self.held(socket) else { return }
    drop(held, code: .normalClosure, reason: nil)
  }

  func closeAll() {
    switch state {
    case .primed(let line), .held(let line): drop(line, code: .goingAway, reason: "the store closed")
    case .idle, .down: break
    }
    state = .down
  }

  fileprivate func opened(_ line: Line) {
    owner.run {
      switch self.state {
      case .primed(let primed) where primed === line:
        if case .primed = line.link { line.link = .accepted }
      case .held(let held) where held === line:
        self.open(line)
      case .idle, .primed, .held, .down:
        return
      }
    }
  }

  /// docs/spec/runtime/swift.yaml, Socket
  private func open(_ held: Line) {
    guard let core = owner.core, case .dialed(let socket) = held.link else { return }
    Platform.mark("connected")
    held.link = .open(socket)
    owner.give(.connected(socket: socket))
    held.receive(into: core, socket: socket, first: true)
  }

  /// docs/spec/runtime/swift.yaml, Socket
  fileprivate func frame(_ held: Line, _ text: String, into core: Core, socket: UInt32, first: Bool) -> Bool {
    if first { Platform.mark("frame") }
    do {
      guard let unread = try core.frame(socket: socket, text: text) else { return true }
      owner.run {
        guard self.held(socket) === held else { return }
        self.drop(held, code: .normalClosure, reason: unread)
        self.owner.give(.closed(socket: socket, reason: unread))
      }
      return false
    } catch {
      end(held, "websocket error: \(error.localizedDescription)")
      return false
    }
  }

  fileprivate func end(_ held: Line, _ reason: String, code: UInt32? = nil) {
    owner.run { self.ended(held, reason, code) }
  }

  /// docs/spec/runtime/swift.yaml, Socket
  private func ended(_ line: Line, _ reason: String, _ code: UInt32?) {
    line.session.finishTasksAndInvalidate()
    switch state {
    case .primed(let primed) where primed === line:
      line.link = .dropped
      state = .idle
    case .held(let held) where held === line:
      gone(line, reason, code: code)
      line.link = .dropped
      state = .down
    case .idle, .primed, .held, .down:
      return
    }
  }

  /// docs/spec/runtime/swift.yaml, Socket
  private func gone(_ held: Line, _ reason: String, code: UInt32? = nil) {
    switch held.link {
    case .open(let socket):
      owner.give(.closed(socket: socket, reason: reason, code: code))
    case .dialed(let socket):
      owner.give(.connected(socket: socket, failure: Wire.HostFailure(kind: .network, message: reason)))
    case .primed, .accepted, .dropped:
      break
    }
  }

  /// docs/spec/runtime/swift.yaml, Socket
  private func drop(_ line: Line, code: URLSessionWebSocketTask.CloseCode, reason: String?) {
    switch state {
    case .primed(let held), .held(let held):
      if held === line { state = .down }
    case .idle, .down:
      break
    }
    switch line.link {
    case .accepted, .open:
      line.task.cancel(with: code, reason: reason.map { Data($0.utf8) })
    case .primed, .dialed, .dropped:
      line.task.cancel()
    }
    line.link = .dropped
    line.session.finishTasksAndInvalidate()
  }
}

/// docs/spec/runtime/swift.yaml, Socket
private final class Line: NSObject, URLSessionWebSocketDelegate {
  /// docs/spec/sync/driver.yaml, Early; docs/spec/runtime/swift.yaml, Socket
  enum Link {
    case primed
    case accepted
    case dialed(UInt32)
    case open(UInt32)
    case dropped

    var socket: UInt32? {
      switch self {
      case .dialed(let socket), .open(let socket): return socket
      case .primed, .accepted, .dropped: return nil
      }
    }
  }

  var link: Link
  let request: URLRequest
  private weak var sockets: Sockets?
  private(set) var session: URLSession!
  private(set) var task: URLSessionWebSocketTask!

  init(link: Link, request: URLRequest, sockets: Sockets) {
    self.link = link
    self.request = request
    self.sockets = sockets
    super.init()
    let queue = OperationQueue()
    queue.maxConcurrentOperationCount = 1
    session = URLSession(configuration: unboundedConfiguration(), delegate: self, delegateQueue: queue)
    task = session.webSocketTask(with: request)
    // docs/spec/runtime/swift.yaml, Socket
    task.maximumMessageSize = Int.max
  }

  func urlSession(
    _ session: URLSession, webSocketTask: URLSessionWebSocketTask,
    didOpenWithProtocol protocol: String?
  ) {
    sockets?.opened(self)
  }

  func urlSession(
    _ session: URLSession, webSocketTask: URLSessionWebSocketTask,
    didCloseWith closeCode: URLSessionWebSocketTask.CloseCode, reason: Data?
  ) {
    finish(
      reason.map { String(decoding: $0, as: UTF8.self) } ?? "",
      code: UInt32(exactly: closeCode.rawValue))
  }

  func urlSession(_ session: URLSession, task: URLSessionTask, didCompleteWithError error: Error?) {
    finish(error.map { "websocket error: \($0.localizedDescription)" } ?? "websocket closed")
  }

  /// docs/spec/runtime/swift.yaml, Socket
  func receive(into core: Core, socket: UInt32, first: Bool) {
    task.receive { [weak self] result in
      guard let self, let sockets = self.sockets else { return }
      switch result {
      case .success(.string(let text)):
        if sockets.frame(self, text, into: core, socket: socket, first: first) {
          self.receive(into: core, socket: socket, first: false)
        }
      case .success:
        self.receive(into: core, socket: socket, first: first)
      case .failure(let error):
        self.finish("websocket error: \(error.localizedDescription)")
      }
    }
  }

  private func finish(_ reason: String, code: UInt32? = nil) {
    guard let sockets else { return }
    sockets.end(self, reason, code: code)
  }
}
