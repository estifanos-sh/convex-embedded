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
  private unowned let device: Device
  private var line: Line?
  private var early: Line?
  private var dialed = false

  init(device: Device) {
    self.device = device
  }

  /// docs/spec/sync/driver.yaml, Early
  func prime(url: String, client: String) {
    guard !dialed, early == nil, let request = Self.request(url, client) else { return }
    let made = Line(socket: 0, request: request, sockets: self)
    early = made
    made.task.resume()
  }

  func connect(socket: UInt32, url: String, client: String) {
    if let line { drop(line, code: .normalClosure, reason: nil) }
    dialed = true
    if let primed = early {
      early = nil
      if primed.request.url?.absoluteString == url, primed.request.value(forHTTPHeaderField: Self.header) == client {
        primed.socket = socket
        line = primed
        if primed.opened { open(primed) }
        return
      }
      drop(primed, code: .normalClosure, reason: nil)
    }
    guard let request = Self.request(url, client) else {
      return device.give(
        .connected(socket: socket, failure: Wire.HostFailure(kind: .network, message: "The websocket URL is invalid.")))
    }
    let made = Line(socket: socket, request: request, sockets: self)
    line = made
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

  /// Sends `message` on `socket`. A socket that cannot take it is let go of and its end reported,
  /// once; a socket the host no longer holds had its end reported when it was let go of.
  func send(socket: UInt32, message: String) {
    guard let held = line, held.socket == socket else { return }
    guard held.opened else {
      drop(held, code: .normalClosure, reason: nil)
      return gone(held, "FailedToSendMessage: websocket is not connected")
    }
    held.task.send(.string(message)) { [weak self] error in
      guard let error, let self else { return }
      self.end(held, "FailedToSendMessage: \(error.localizedDescription)")
    }
  }

  func close(socket: UInt32) {
    guard let held = line, held.socket == socket else { return }
    drop(held, code: .normalClosure, reason: nil)
  }

  func closeAll() {
    if let early { drop(early, code: .goingAway, reason: "the store closed") }
    if let line { drop(line, code: .goingAway, reason: "the store closed") }
  }

  fileprivate func opened(_ held: Line) {
    device.run {
      if self.early === held {
        held.opened = true
      } else if self.line === held {
        self.open(held)
      }
    }
  }

  private func open(_ held: Line) {
    Device.mark("connected")
    held.opened = true
    device.give(.connected(socket: held.socket))
    held.receive()
  }

  /// Hands the core one frame, waiting until it took it; whether the line reads on. Called on the
  /// line's own delegate queue, never the device's.
  fileprivate func frame(_ held: Line, _ text: String) -> Bool {
    guard let core = device.core else { return false }
    if !held.framed {
      held.framed = true
      Device.mark("frame")
    }
    do {
      guard let unread = try core.frame(socket: held.socket, text: text) else { return true }
      device.run {
        guard self.line === held else { return }
        self.drop(held, code: .normalClosure, reason: unread)
        self.device.give(.closed(socket: held.socket, reason: unread))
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

  /// `held` ended by its own event: its end is reported once, if the host still holds it.
  private func ended(_ held: Line, _ reason: String, _ code: UInt32?) {
    held.session.finishTasksAndInvalidate()
    if early === held { early = nil }
    guard line === held else { return }
    line = nil
    gone(held, reason, code: code)
  }

  private func gone(_ held: Line, _ reason: String, code: UInt32? = nil) {
    if held.opened {
      device.give(.closed(socket: held.socket, reason: reason, code: code))
    } else {
      device.give(
        .connected(socket: held.socket, failure: Wire.HostFailure(kind: .network, message: reason)))
    }
  }

  /// Lets go of `held`: none of its events reaches the host again. One still connecting has no
  /// close to send and is cancelled, so a handshake that never answers keeps no connection.
  private func drop(_ held: Line, code: URLSessionWebSocketTask.CloseCode, reason: String?) {
    if line === held { line = nil }
    if early === held { early = nil }
    if held.opened {
      held.task.cancel(with: code, reason: reason.map { Data($0.utf8) })
    } else {
      held.task.cancel()
    }
    held.session.finishTasksAndInvalidate()
  }
}

/// One socket's session and its delegate, on a delegate queue of its own: its receive handler
/// waits until the core takes each frame.
private final class Line: NSObject, URLSessionWebSocketDelegate {
  /// Written on the device's queue alone, and read by `frame` only once a dial holds the line.
  var socket: UInt32
  let request: URLRequest
  private weak var sockets: Sockets?
  private(set) var session: URLSession!
  private(set) var task: URLSessionWebSocketTask!
  /// Read and written on the device's queue alone.
  var opened = false
  var framed = false

  init(socket: UInt32, request: URLRequest, sockets: Sockets) {
    self.socket = socket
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

  func receive() {
    task.receive { [weak self] result in
      guard let self, let sockets = self.sockets else { return }
      switch result {
      case .success(.string(let text)):
        if sockets.frame(self, text) { self.receive() }
      case .success:
        self.receive()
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
