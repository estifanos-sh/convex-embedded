import Foundation

/// URLSession has no way to switch its request and resource timeouts off: the largest value the
/// framework converts to milliseconds stands for none, so a transfer or a socket ends on its event.
let unbounded = TimeInterval(Int32.max)

/// Ephemeral, uncached and cookieless, as OkHttp's default and Convex's own `fetch`: a default
/// session opens the URL cache and HTTP service databases first.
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

/// The replication client's socket, one `URLSessionWebSocketTask` at a time, read one message at a
/// time: the next `receive` is made only once the core took the frame before it, so a slow core
/// leaves frames in the TCP connection rather than queued here. The core keeps every clock of a
/// socket, its reconnect backoff and its silence close, and closes the socket through `close`
/// when one fires. Every method runs on the device's queue.
final class Sockets {
  /// The line the host holds, changed on the device's queue alone: none yet, one primed before the
  /// core dialed (docs/spec/sync/driver.yaml, Early), the one the core dialed, or none since the
  /// core dialed, until it dials again.
  private enum State {
    case idle
    case primed(Line)
    case held(Line)
    case down
  }

  private unowned let device: Host
  private var state = State.idle

  init(device: Host) {
    self.device = device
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
      return device.give(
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

  /// The line the core dialed as `socket`, while the host holds it.
  private func held(_ socket: UInt32) -> Line? {
    guard case .held(let line) = state, line.link.socket == socket else { return nil }
    return line
  }

  /// Sends `message` on `socket`. A socket that cannot take it is let go of and its end reported,
  /// once; a socket the host no longer holds had its end reported when it was let go of.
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
    device.run {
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

  /// Tells the core `held` is connected and starts reading it into the core that holds it now.
  private func open(_ held: Line) {
    guard let core = device.core, case .dialed(let socket) = held.link else { return }
    Host.mark("connected")
    held.link = .open(socket)
    device.give(.connected(socket: socket))
    held.receive(into: core, socket: socket, first: true)
  }

  /// Hands `core` one frame of `socket`, waiting until it took it; whether the line reads on.
  /// Called on the line's own delegate queue, never the device's.
  fileprivate func frame(_ held: Line, _ text: String, into core: Core, socket: UInt32, first: Bool) -> Bool {
    if first { Host.mark("frame") }
    do {
      guard let unread = try core.frame(socket: socket, text: text) else { return true }
      device.run {
        guard self.held(socket) === held else { return }
        self.drop(held, code: .normalClosure, reason: unread)
        self.device.give(.closed(socket: socket, reason: unread))
      }
      return false
    } catch {
      end(held, "websocket error: \(error.localizedDescription)")
      return false
    }
  }

  fileprivate func end(_ held: Line, _ reason: String, code: UInt32? = nil) {
    device.run { self.ended(held, reason, code) }
  }

  /// `line` ended by its own event: its end is reported once, if the host still holds it.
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

  /// Reports the end of `held` to the core: a close once it was open, else a failed connect.
  private func gone(_ held: Line, _ reason: String, code: UInt32? = nil) {
    switch held.link {
    case .open(let socket):
      device.give(.closed(socket: socket, reason: reason, code: code))
    case .dialed(let socket):
      device.give(.connected(socket: socket, failure: Wire.HostFailure(kind: .network, message: reason)))
    case .primed, .accepted, .dropped:
      break
    }
  }

  /// Lets go of `line`: none of its events reaches the host again. One still connecting has no
  /// close to send and is cancelled, so a handshake that never answers keeps no connection.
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

/// One socket's session and its delegate, on a delegate queue of its own: its receive handler
/// waits until the core takes each frame.
private final class Line: NSObject, URLSessionWebSocketDelegate {
  /// Where the socket stands, on the device's queue alone: dialed before the core asked for it
  /// (docs/spec/sync/driver.yaml, Early), and opened so; dialed as the core's numbered socket;
  /// told to the core as connected; or let go of.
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
    // A frame is as large as the deployment makes it; only one is held at a time.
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

  /// Reads the next message into `core` as the frame of `socket`, both fixed when the core was
  /// told the socket connected, so this queue reads nothing the device's queue writes; `first`
  /// until a frame was read.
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
