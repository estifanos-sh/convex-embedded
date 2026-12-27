import Foundation

/// docs/spec/runtime/swift.yaml, Transferred
final class Transfers {
  private unowned let owner: any Owner
  private var downloads: [UInt32: URLSessionTask] = [:]

  init(owner: any Owner) {
    self.owner = owner
  }

  func upload(op: UInt32, upload: Wire.Upload) {
    guard let url = URL(string: upload.uploadUrl), let core = owner.core else {
      return owner.give(.uploaded(op: op, result: .failed(failure: Self.failed("The upload URL is invalid."))))
    }
    var request = URLRequest(url: url)
    request.timeoutInterval = unbounded
    request.httpMethod = "POST"
    request.setValue(String(upload.size), forHTTPHeaderField: "Content-Length")
    if let type = upload.contentType { request.setValue(type, forHTTPHeaderField: "Content-Type") }
    let transfer = Transfer(body: { index in try core.chunk(op: op, index: index) }) {
      [owner] result in
      owner.run {
        switch result {
        case .success(let (status, body)):
          owner.give(
            .uploaded(
              op: op,
              result: .replied(
                reply: Wire.UploadReply(
                  status: UInt32(clamping: status), body: String(decoding: body, as: UTF8.self)))))
        case .failure(let error):
          owner.give(.uploaded(op: op, result: .failed(failure: Self.failed(error.localizedDescription))))
        }
      }
    }
    transfer.start { $0.uploadTask(withStreamedRequest: request) }
  }

  func download(op: UInt32, url: String, chunk: UInt32) {
    guard let target = URL(string: url), let core = owner.core else {
      return owner.give(.downloaded(op: op, result: .failed(failure: Self.failed("The download URL is invalid."))))
    }
    var request = URLRequest(url: target)
    request.timeoutInterval = unbounded
    let transfer = Transfer(sink: { piece in try core.append(op: op, piece: piece) }) {
      [owner, weak self] result in
      owner.run {
        self?.downloads[op] = nil
        switch result {
        case .success(let (status, _)):
          owner.give(.downloaded(op: op, result: .replied(status: UInt32(clamping: status))))
        case .failure(let error):
          owner.give(.downloaded(op: op, result: .failed(failure: Self.failed(error.localizedDescription))))
        }
      }
    }
    downloads[op] = transfer.start { $0.dataTask(with: request) }
  }

  /// docs/spec/runtime/swift.yaml, Transferred
  func cancel(op: UInt32) {
    downloads[op]?.cancel()
  }

  /// docs/spec/runtime/swift.yaml, Transferred
  func abort() {
    for task in downloads.values { task.cancel() }
    downloads = [:]
  }

  /// docs/spec/runtime/calls.yaml, Fetch; docs/spec/runtime/swift.yaml, Transferred
  func fetch(op: UInt32, request: Wire.FetchRequest) {
    guard let target = URL(string: request.url) else {
      return owner.give(.fetched(op: op, result: .failed(failure: Self.failed("The fetch URL is invalid."))))
    }
    var built = URLRequest(url: target)
    built.timeoutInterval = unbounded
    built.httpMethod = request.method
    for header in request.headers { built.addValue(header.value, forHTTPHeaderField: header.name) }
    built.httpBody = request.body.map { Data($0) }
    Self.fetching.dataTask(with: built) { [owner] data, response, error in
      let input: Wire.CoreInput
      if let response = response as? HTTPURLResponse {
        let headers = response.allHeaderFields.map { name, value in
          Wire.Header(name: String(describing: name).lowercased(), value: String(describing: value))
        }
        input = .fetched(
          op: op,
          result: .replied(
            reply: Wire.FetchReply(
              status: UInt32(clamping: response.statusCode),
              statusText: HTTPURLResponse.localizedString(forStatusCode: response.statusCode),
              headers: headers, body: [UInt8](data ?? Data()),
              url: response.url?.absoluteString ?? request.url)))
      } else {
        input = .fetched(
          op: op,
          result: .failed(
            failure: Self.failed(error?.localizedDescription ?? "The fetch answered no response.")))
      }
      owner.run { owner.give(input) }
    }.resume()
  }

  private static func failed(_ message: String) -> Wire.HostFailure {
    Wire.HostFailure(kind: .network, message: message)
  }

  private static let fetching = URLSession(
    configuration: unboundedConfiguration(), delegate: Unredirected(), delegateQueue: nil)
}

/// docs/spec/runtime/swift.yaml, Transferred
private final class Unredirected: NSObject, URLSessionTaskDelegate {
  func urlSession(
    _ session: URLSession, task: URLSessionTask,
    willPerformHTTPRedirection response: HTTPURLResponse, newRequest request: URLRequest,
    completionHandler: @escaping (URLRequest?) -> Void
  ) {
    completionHandler(nil)
  }
}

/// docs/spec/runtime/swift.yaml, Transferred
private final class Transfer: NSObject, URLSessionDataDelegate {
  private enum Kind {
    case upload(body: (UInt32) throws -> Data?)
    case fed(body: (UInt32) throws -> Data?, Feed)
    case download(sink: (Data) throws -> Void)
  }

  private enum Phase {
    case asked
    case answered(status: Int, body: Data)
    case failed(Error)
  }

  private var kind: Kind
  private let done: (Result<(Int, Data), Error>) -> Void
  private var phase = Phase.asked

  init(body: @escaping (UInt32) throws -> Data?, done: @escaping (Result<(Int, Data), Error>) -> Void) {
    self.kind = .upload(body: body)
    self.done = done
  }

  init(sink: @escaping (Data) throws -> Void, done: @escaping (Result<(Int, Data), Error>) -> Void) {
    self.kind = .download(sink: sink)
    self.done = done
  }

  /// docs/spec/runtime/swift.yaml, Transferred
  @discardableResult
  func start(_ make: (URLSession) -> URLSessionTask) -> URLSessionTask {
    let queue = OperationQueue()
    queue.maxConcurrentOperationCount = 1
    let session = URLSession(configuration: unboundedConfiguration(), delegate: self, delegateQueue: queue)
    let task = make(session)
    task.resume()
    session.finishTasksAndInvalidate()
    return task
  }

  private func fail(_ error: Error, _ task: URLSessionTask) {
    if case .failed = phase { return }
    phase = .failed(error)
    task.cancel()
  }

  // docs/spec/runtime/swift.yaml, Transferred
  func urlSession(
    _ session: URLSession, task: URLSessionTask,
    needNewBodyStream completionHandler: @escaping (InputStream?) -> Void
  ) {
    let body: (UInt32) throws -> Data?
    switch kind {
    case .upload(let asked), .fed(let asked, _): body = asked
    case .download: return completionHandler(nil)
    }
    do {
      guard let first = try body(0) else {
        kind = .upload(body: body)
        return completionHandler(InputStream(data: Data()))
      }
      var input: InputStream?
      var output: OutputStream?
      Stream.getBoundStreams(withBufferSize: max(first.count, 1), inputStream: &input, outputStream: &output)
      guard let input, let output else { return completionHandler(nil) }
      output.open()
      kind = .fed(body: body, Feed(output: output, pending: first))
      try feed()
      completionHandler(input)
    } catch {
      fail(error, task)
      completionHandler(nil)
    }
  }

  // docs/spec/runtime/swift.yaml, Transferred
  func urlSession(
    _ session: URLSession, task: URLSessionTask, didSendBodyData bytesSent: Int64,
    totalBytesSent: Int64, totalBytesExpectedToSend: Int64
  ) {
    do {
      try feed()
    } catch {
      fail(error, task)
    }
  }

  /// docs/spec/runtime/swift.yaml, Transferred
  private func feed() throws {
    guard case .fed(let body, var held) = kind else { return }
    defer { kind = held.output.streamStatus == .closed ? .upload(body: body) : .fed(body: body, held) }
    while held.output.hasSpaceAvailable {
      if held.offset == held.pending.count {
        guard let chunk = try body(held.index) else { return held.output.close() }
        held = Feed(output: held.output, pending: chunk, index: held.index + 1)
      }
      let written = held.pending.withUnsafeBytes { raw -> Int in
        guard let base = raw.bindMemory(to: UInt8.self).baseAddress else { return 0 }
        return held.output.write(base + held.offset, maxLength: held.pending.count - held.offset)
      }
      guard written > 0 else { return }
      held.offset += written
    }
  }

  func urlSession(
    _ session: URLSession, dataTask: URLSessionDataTask, didReceive response: URLResponse,
    completionHandler: @escaping (URLSession.ResponseDisposition) -> Void
  ) {
    if case .asked = phase {
      phase = .answered(status: (response as? HTTPURLResponse)?.statusCode ?? 0, body: Data())
    }
    completionHandler(.allow)
  }

  func urlSession(_ session: URLSession, dataTask: URLSessionDataTask, didReceive data: Data) {
    guard case .answered(let status, var body) = phase else { return }
    switch kind {
    case .upload, .fed:
      phase = .asked
      body.append(data)
      phase = .answered(status: status, body: body)
    case .download(let sink):
      guard (200..<300).contains(status) else { return }
      do {
        try sink(data)
      } catch {
        fail(error, dataTask)
      }
    }
  }

  func urlSession(_ session: URLSession, task: URLSessionTask, didCompleteWithError error: Error?) {
    switch phase {
    case .failed(let failure): done(.failure(failure))
    case .answered(let status, let body):
      done(error.map { .failure($0) } ?? .success((status, body)))
    case .asked:
      done(error.map { .failure($0) } ?? .success((0, Data())))
    }
  }
}

/// docs/spec/runtime/swift.yaml, Transferred
private struct Feed {
  let output: OutputStream
  let pending: Data
  var offset = 0
  var index: UInt32 = 1
}
