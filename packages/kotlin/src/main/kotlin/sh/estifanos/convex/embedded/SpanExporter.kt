package sh.estifanos.convex.embedded

import java.util.concurrent.TimeUnit

/** docs/spec/sync/status.yaml, Exported */
interface SpanExporter {
    fun spanBuilder(spanName: String): SpanBuilder
}

/** docs/spec/sync/status.yaml, Exported */
interface SpanBuilder {
    fun setParent(parent: ExportedSpan): SpanBuilder

    fun setStartTimestamp(startTimestamp: Long, unit: TimeUnit): SpanBuilder

    fun setAttribute(key: String, value: Any): SpanBuilder

    fun startSpan(): ExportedSpan
}

/** docs/spec/sync/status.yaml, Exported */
interface ExportedSpan {
    fun setAttribute(key: String, value: Any): ExportedSpan

    fun addEvent(name: String, attributes: Map<String, Any>, timestamp: Long, unit: TimeUnit): ExportedSpan

    fun setError(description: String): ExportedSpan

    fun end(timestamp: Long, unit: TimeUnit)
}
