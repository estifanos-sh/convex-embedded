package sh.estifanos.convex.embedded

import android.content.Context
import android.content.pm.ApplicationInfo
import sh.estifanos.convex.embedded.wire.Failure
import sh.estifanos.convex.embedded.wire.Outcome
import sh.estifanos.convex.embedded.wire.TickEvent

/** docs/spec/mutations/settlement.yaml, Logged */
internal class Lines(private val debuggable: Boolean) {
  constructor(context: Context?) :
    this(context != null && context.applicationInfo.flags and ApplicationInfo.FLAG_DEBUGGABLE != 0)

  fun refused(event: TickEvent): String? =
    when (event) {
      is TickEvent.Settlement ->
        event.settlement.takeIf { it.outcome == Outcome.Rejected }?.let {
          val code = it.cause?.code ?: it.code ?: "EMBEDDED_REJECTED"
          // docs/spec/fields/sealed.yaml, Quoted
          val reason = it.cause?.message ?: code
          "[CONVEX M(${it.functionName})] $code${shown(": ", reason)} (mutation ${it.mutationId})"
        }
      is TickEvent.Result, is TickEvent.Refusal, is TickEvent.Revision, is TickEvent.Diagnostic,
      is TickEvent.PushError -> null
    }

  fun failed(span: String, failure: Failure): String = "$span: ${failure.code ?: ""}${shown(" ", failure.message)}"

  fun ended(failure: Failure): String = failed("replication.ended", failure)

  fun caught(what: String, error: Throwable): String {
    val code = (error as? ClientException.ConvexException)?.let { EmbeddedErrorCode.decode(it.data)?.code }
    return "$what: ${code ?: error.javaClass.simpleName}"
  }

  fun whole(error: Throwable): Throwable? = error.takeIf { debuggable }

  private fun shown(separator: String, message: String): String = if (debuggable) separator + message else ""
}
