package sh.estifanos.convex.embedded.platform

import sh.estifanos.convex.embedded.host.Native
import sh.estifanos.convex.embedded.wire.CoreInput
import sh.estifanos.convex.embedded.wire.DownloadResult
import sh.estifanos.convex.embedded.wire.HostFailure
import sh.estifanos.convex.embedded.wire.HostFailureKind
import sh.estifanos.convex.embedded.wire.FetchReply
import sh.estifanos.convex.embedded.wire.FetchRequest
import sh.estifanos.convex.embedded.wire.FetchResult
import sh.estifanos.convex.embedded.wire.Header
import sh.estifanos.convex.embedded.wire.Upload
import sh.estifanos.convex.embedded.wire.UploadReply
import sh.estifanos.convex.embedded.wire.UploadResult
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

/// docs/spec/runtime/kotlin.yaml, Transferred
internal class Transfers(private val owner: Owner) {
  // docs/spec/runtime/kotlin.yaml, Transferred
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
        CoreInput.Uploaded(op, UploadResult.Replied(reply))
      } catch (error: Exception) {
        CoreInput.Uploaded(op, UploadResult.Failed(HostFailure(HostFailureKind.Network, error.message ?: error.javaClass.simpleName)))
      }
      withContext(owner.host) { owner.give(input) }
    }
  }

  private fun post(op: Long, upload: Upload): UploadReply {
    val type = upload.contentType?.toMediaTypeOrNull()
    val body = object : RequestBody() {
      override fun contentType() = type

      override fun contentLength() = upload.size

      // docs/spec/runtime/kotlin.yaml, Transferred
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
        CoreInput.Downloaded(op, DownloadResult.Replied(fetch(op, call, chunk.toInt()).toLong()))
      } catch (error: Exception) {
        CoreInput.Downloaded(op, DownloadResult.Failed(HostFailure(HostFailureKind.Network, error.message ?: error.javaClass.simpleName)))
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

  /// docs/spec/runtime/kotlin.yaml, Transferred
  fun cancel(op: Long) {
    downloads[op]?.cancel()
  }

  /// docs/spec/runtime/kotlin.yaml, Transferred
  fun abort() {
    for (call in downloads.values) call.cancel()
    downloads.clear()
  }

  /// docs/spec/runtime/kotlin.yaml, Transferred
  fun fetch(op: Long, request: FetchRequest) {
    owner.scope.launch(Dispatchers.IO) {
      val input = try {
        CoreInput.Fetched(op, FetchResult.Replied(perform(request)))
      } catch (error: Exception) {
        CoreInput.Fetched(op, FetchResult.Failed(HostFailure(HostFailureKind.Network, error.message ?: error.javaClass.simpleName)))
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
