import Foundation

/// docs/spec/sync/status.yaml, Exported
public protocol SpanExporter: AnyObject {
  func spanBuilder(spanName: String) -> any SpanBuilder
}

/// docs/spec/sync/status.yaml, Exported
public protocol SpanBuilder: AnyObject {
  @discardableResult func setParent(_ parent: any ExportedSpan) -> Self
  @discardableResult func setStartTime(time: Date) -> Self
  @discardableResult func setAttribute(key: String, value: SpanValue) -> Self
  func startSpan() -> any ExportedSpan
}

/// docs/spec/sync/status.yaml, Exported
public protocol ExportedSpan: AnyObject {
  func setAttribute(key: String, value: SpanValue)
  func addEvent(name: String, attributes: [String: SpanValue], timestamp: Date)
  func setError(description: String)
  func end(time: Date)
}

/// docs/spec/sync/status.yaml, Exported
public enum SpanValue: Equatable {
  case string(String)
  case double(Double)
  case bool(Bool)
  case stringArray([String])
}

/// docs/spec/sync/status.yaml, Exported
final class Spans {
  private let exporter: any SpanExporter
  private var open: [UInt32: any ExportedSpan] = [:]

  init(_ exporter: any SpanExporter) {
    self.exporter = exporter
  }

  func span(_ span: Wire.Span) {
    switch span.phase {
    case .open:
      open[span.id] = start(span)
    case .closed(let end, let events):
      self.end(span, end, events, nil)
    case .failed(let end, let events, let failure):
      self.end(span, end, events, failure.message)
    }
  }

  private func start(_ span: Wire.Span) -> any ExportedSpan {
    let builder = exporter.spanBuilder(spanName: span.name).setStartTime(time: Self.date(span.start))
    if let parent = span.parent.flatMap({ open[$0] }) { builder.setParent(parent) }
    for attribute in span.attributes { builder.setAttribute(key: attribute.key, value: Self.value(attribute.value)) }
    return builder.startSpan()
  }

  /// docs/spec/sync/status.yaml, Phase
  private func end(_ span: Wire.Span, _ end: Double, _ events: [Wire.SpanEvent], _ error: String?) {
    let exported = open.removeValue(forKey: span.id) ?? start(span)
    for attribute in span.attributes { exported.setAttribute(key: attribute.key, value: Self.value(attribute.value)) }
    for event in events {
      exported.addEvent(
        name: event.name,
        attributes: Dictionary(event.attributes.map { ($0.key, Self.value($0.value)) }, uniquingKeysWith: { $1 }),
        timestamp: Self.date(event.at))
    }
    if let error { exported.setError(description: error) }
    exported.end(time: Self.date(end))
  }

  private static func value(_ value: Wire.SpanValue) -> SpanValue {
    switch value {
    case .text(let value): .string(value)
    case .number(let value): .double(value)
    case .flag(let value): .bool(value)
    case .texts(let value): .stringArray(value)
    }
  }

  private static func date(_ ms: Double) -> Date {
    Date(timeIntervalSince1970: ms / 1000)
  }
}
