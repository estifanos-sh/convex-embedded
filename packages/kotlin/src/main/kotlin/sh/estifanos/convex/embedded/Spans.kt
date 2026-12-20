package sh.estifanos.convex.embedded

import sh.estifanos.convex.embedded.ExportedSpan
import sh.estifanos.convex.embedded.SpanExporter
import sh.estifanos.convex.embedded.wire.Span
import sh.estifanos.convex.embedded.wire.SpanAttribute
import sh.estifanos.convex.embedded.wire.SpanPhase
import sh.estifanos.convex.embedded.wire.SpanValue
import java.util.concurrent.TimeUnit

/** docs/spec/sync/status.yaml, Exported */
internal class Spans(private val exporter: SpanExporter) {
  private val open = HashMap<Long, ExportedSpan>()

  fun span(span: Span) {
    when (val phase = span.phase) {
      SpanPhase.Open -> open[span.id] = start(span)
      is SpanPhase.Closed -> end(span, phase.end, phase.events, null)
      is SpanPhase.Failed -> end(span, phase.end, phase.events, phase.failure.message)
    }
  }

  private fun start(span: Span): ExportedSpan {
    val builder = exporter.spanBuilder(span.name).setStartTimestamp(micros(span.start), TimeUnit.MICROSECONDS)
    span.parent?.let(open::get)?.let(builder::setParent)
    for (attribute in span.attributes) builder.setAttribute(attribute.key, value(attribute.value))
    return builder.startSpan()
  }

  /** docs/spec/sync/status.yaml, Phase */
  private fun end(span: Span, end: Double, events: List<sh.estifanos.convex.embedded.wire.SpanEvent>, error: String?) {
    val exported = open.remove(span.id) ?: start(span)
    for (attribute in span.attributes) exported.setAttribute(attribute.key, value(attribute.value))
    for (event in events) {
      exported.addEvent(event.name, attributes(event.attributes), micros(event.at), TimeUnit.MICROSECONDS)
    }
    error?.let(exported::setError)
    exported.end(micros(end), TimeUnit.MICROSECONDS)
  }

  private fun attributes(attributes: List<SpanAttribute>): Map<String, Any> =
    attributes.associate { it.key to value(it.value) }

  private fun value(value: SpanValue): Any = when (value) {
    is SpanValue.Text -> value.value
    is SpanValue.Number -> value.value
    is SpanValue.Flag -> value.value
    is SpanValue.Texts -> value.value
  }

  private fun micros(ms: Double): Long = (ms * 1000.0).toLong()
}
