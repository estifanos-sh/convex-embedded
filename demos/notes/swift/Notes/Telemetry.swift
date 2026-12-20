import ConvexEmbedded
import Foundation
import UIKit

/// The client's span exporter for the demo: each finished span is kept and posted in batches to the
/// deployment's `<site>/telemetry` with `URLSession`, never through the embedded client, so what it
/// sends never moves what it measures. A batch leaves when a replication turn ends, when it holds 64
/// spans, or on `flush` (the app backgrounds); one request is in flight at a time, and what finishes
/// meanwhile leaves when it answers. Its state lives on its own queue.
final class Telemetry: SpanExporter, @unchecked Sendable {
  private let endpoint: URL
  private let origin: [String: String]
  private let queue = DispatchQueue(label: "notes.telemetry")
  private var kept: [[String: any Sendable]] = []
  private var state = State.idle

  private enum State {
    case idle
    case posted(URLSessionDataTask)
  }

  @MainActor init?(site: String, deployment: String) {
    guard let endpoint = URL(string: "\(site)/telemetry") else { return nil }
    self.endpoint = endpoint
    let build = Bundle.main.infoDictionary?["CFBundleVersion"] as? String ?? "0"
    origin = [
      "platform": "ios",
      "device": UIDevice.current.identifierForVendor?.uuidString ?? UIDevice.current.model,
      "build": build,
      "deployment": deployment,
    ]
    NotificationCenter.default.addObserver(
      forName: UIApplication.didEnterBackgroundNotification, object: nil, queue: nil
    ) { [weak self] _ in self?.flush() }
  }

  func spanBuilder(spanName: String) -> any SpanBuilder {
    Builder(name: spanName, telemetry: self)
  }

  /// Posts what is kept now.
  func flush() {
    queue.async { self.post() }
  }

  fileprivate func finish(_ span: [String: any Sendable], turn: Bool) {
    queue.async {
      self.kept.append(span)
      if turn || self.kept.count >= 64 { self.post() }
    }
  }

  private func post() {
    guard case .idle = state, !kept.isEmpty else { return }
    var body: [String: any Sendable] = origin
    body["spans"] = kept
    kept = []
    guard let data = try? JSONSerialization.data(withJSONObject: body) else { return }
    var request = URLRequest(url: endpoint)
    request.httpMethod = "POST"
    request.setValue("text/plain", forHTTPHeaderField: "Content-Type")
    request.httpBody = data
    let task = URLSession.shared.dataTask(with: request) { [weak self] _, _, _ in
      guard let self else { return }
      self.queue.async {
        self.state = .idle
        if self.kept.count >= 64 { self.post() }
      }
    }
    state = .posted(task)
    task.resume()
  }

  static func json(_ value: ConvexEmbedded.SpanValue) -> any Sendable {
    switch value {
    case .string(let value): value
    case .double(let value): value
    case .bool(let value): value
    case .stringArray(let value): value
    }
  }
}

private final class Builder: SpanBuilder {
  private let name: String
  private let telemetry: Telemetry
  private var start = Date()
  private var attributes: [String: any Sendable] = [:]

  init(name: String, telemetry: Telemetry) {
    self.name = name
    self.telemetry = telemetry
  }

  func setParent(_ parent: any ExportedSpan) -> Self { self }

  func setStartTime(time: Date) -> Self {
    start = time
    return self
  }

  func setAttribute(key: String, value: ConvexEmbedded.SpanValue) -> Self {
    attributes[key] = Telemetry.json(value)
    return self
  }

  func startSpan() -> any ExportedSpan {
    Recorded(name: name, start: start, attributes: attributes, telemetry: telemetry)
  }
}

private final class Recorded: ExportedSpan {
  private let name: String
  private let start: Date
  private var attributes: [String: any Sendable]
  private var error: String?
  private var events: [[String: any Sendable]] = []
  private let telemetry: Telemetry

  init(name: String, start: Date, attributes: [String: any Sendable], telemetry: Telemetry) {
    self.name = name
    self.start = start
    self.attributes = attributes
    self.telemetry = telemetry
  }

  func setAttribute(key: String, value: ConvexEmbedded.SpanValue) {
    attributes[key] = Telemetry.json(value)
  }

  func addEvent(name: String, attributes: [String: ConvexEmbedded.SpanValue], timestamp: Date) {
    events.append([
      "name": name,
      "offset": timestamp.timeIntervalSince(start) * 1000,
      "attributes": attributes.map { ["key": $0.key, "value": Telemetry.json($0.value)] as [String: any Sendable] },
    ])
  }

  func setError(description: String) {
    error = description
  }

  func end(time: Date) {
    var span: [String: any Sendable] = [
      "name": name,
      "start": start.timeIntervalSince1970 * 1000,
      "end": time.timeIntervalSince1970 * 1000,
      "attributes": attributes.map { ["key": $0.key, "value": $0.value] as [String: any Sendable] },
      "events": events,
    ]
    if let error { span["error"] = error }
    telemetry.finish(span, turn: name == "remote.tick")
  }
}
