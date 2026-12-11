package dev.convex.embedded.platform

import dev.convex.embedded.host.Native
import dev.convex.embedded.wire.CoreInput
import dev.convex.embedded.wire.HostFailure
import dev.convex.embedded.wire.HostFailureKind
import dev.convex.embedded.wire.FetchReply
import dev.convex.embedded.wire.FetchRequest
import dev.convex.embedded.wire.Header
import dev.convex.embedded.wire.Upload
import dev.convex.embedded.wire.UploadReply
import java.nio.ByteBuffer
import java.util.concurrent.TimeUnit
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import okhttp3.Call
import okhttp3.MediaType.Companion.toMediaTypeOrNull
import okhttp3.OkHttpClient
import okhttp3.Request
import okhttp3.RequestBody
import okhttp3.RequestBody.Companion.toRequestBody
import okhttp3.Response
import okhttp3.ResponseBody
import okio.BufferedSink

/**
 * The transfers and fetches the core asks of its host, run on OkHttp: an upload reads its bytes a
 * chunk at a time as OkHttp writes the body, and a download appends its body in the pieces it
 * receives, each by the operation, so no file's bytes pass through a heap allocation larger than a
 * chunk. A download ends by its answer or the core's cancel; an upload ends by its answer alone.
 */
internal class Transfers(private val owner: Owner) {
  // OkHttp ends a connect, read or write after 10 s by default; a wait here ends on its event.
  private val client = OkHttpClient.Builder()
    .connectTimeout(0, TimeUnit.MILLISECONDS)
    .readTimeout(0, TimeUnit.MILLISECONDS)
    .writeTimeout(0, TimeUnit.MILLISECONDS)
    .build()
  private val plain = client.newBuilder().followRedirects(false).followSslRedirects(false).build()
  private val downloads = HashMap<Long, Call>()

  fun upload(op: Long, upload: Upload) {
    owner.scope.launch(Dispatchers.IO) {
      val input = try {
        val reply = post(op, upload)
        CoreInput.Uploaded(op, reply = reply)
      } catch (error: Exception) {
        CoreInput.Uploaded(op, failure = HostFailure(HostFailureKind.Network, error.message ?: error.javaClass.simpleName))
      }
      withContext(owner.host) { owner.give(input) }
    }
  }

  private fun post(op: Long, upload: Upload): UploadReply {
    val type = upload.contentType?.toMediaTypeOrNull()
    val body = object : RequestBody() {
      override fun contentType() = type

      override fun contentLength() = upload.size

      // A body is written again on a retry or a redirect, so each write starts at chunk 0.
      override fun writeTo(sink: BufferedSink) {
        var index = 0
        var buffer: ByteBuffer? = null
        while (true) {
          val chunk = Native.transferChunk(owner.handle, op.toInt(), index, buffer) ?: return
          sink.write(chunk)
          buffer = chunk
          index += 1
        }
      }
    }
    val request = Request.Builder().url(upload.uploadUrl).post(body).build()
    return client.newCall(request).execute().use { response ->
      UploadReply(response.code.toLong(), response.content.string())
    }
  }

  fun download(op: Long, url: String, chunk: Long) {
    val call = client.newCall(Request.Builder().url(url).build())
    downloads[op] = call
    owner.scope.launch(Dispatchers.IO) {
      val input = try {
        CoreInput.Downloaded(op, status = fetch(op, call, chunk.toInt()).toLong())
      } catch (error: Exception) {
        CoreInput.Downloaded(op, failure = HostFailure(HostFailureKind.Network, error.message ?: error.javaClass.simpleName))
      }
      withContext(owner.host) {
        downloads.remove(op)
        owner.give(input)
      }
    }
  }

  private fun fetch(op: Long, call: Call, chunk: Int): Int =
    call.execute().use { response ->
      val source = response.content.source()
      if (response.isSuccessful) {
        val piece = ByteBuffer.allocateDirect(chunk)
        while (true) {
          piece.clear()
          if (source.read(piece) == -1) break
          Native.transferAppend(owner.handle, op.toInt(), piece, piece.position())
        }
      }
      response.code
    }

  /** Cancels the download the core abandoned; its answer still follows. */
  fun cancel(op: Long) {
    downloads[op]?.cancel()
  }

  /** Cancels every download: the owner closes, so the core no longer asks. */
  fun abort() {
    for (call in downloads.values) call.cancel()
    downloads.clear()
  }

  /** An action's `fetch`, performed here: redirects are not followed, as the action follows them itself. */
  fun fetch(op: Long, request: FetchRequest) {
    owner.scope.launch(Dispatchers.IO) {
      val input = try {
        CoreInput.Fetched(op, reply = perform(request))
      } catch (error: Exception) {
        CoreInput.Fetched(op, failure = HostFailure(HostFailureKind.Network, error.message ?: error.javaClass.simpleName))
      }
      withContext(owner.host) { owner.give(input) }
    }
  }

  private fun perform(request: FetchRequest): FetchReply {
    val body = request.body?.toRequestBody()
    val built = Request.Builder().url(request.url)
    for (header in request.headers) built.addHeader(header.name, header.value)
    built.method(request.method, body)
    return plain.newCall(built.build()).execute().use { response ->
      FetchReply(
        status = response.code.toLong(),
        statusText = response.message,
        headers = response.headers.map { (name, value) -> Header(name, value) },
        body = response.content.bytes(),
        url = response.request.url.toString(),
      )
    }
  }
}

/** docs/spec/runtime/native.yaml, Linked */
private val Response.content: ResponseBody
  get() = checkNotNull(body)
