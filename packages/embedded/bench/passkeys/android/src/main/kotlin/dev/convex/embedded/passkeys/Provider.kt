package dev.convex.embedded.passkeys

import android.app.Activity
import android.app.PendingIntent
import android.content.Intent
import android.content.pm.SigningInfo
import android.os.Bundle
import android.os.CancellationSignal
import android.os.OutcomeReceiver
import android.util.Log
import androidx.credentials.CreatePublicKeyCredentialRequest
import androidx.credentials.CreatePublicKeyCredentialResponse
import androidx.credentials.GetCredentialResponse
import androidx.credentials.GetPublicKeyCredentialOption
import androidx.credentials.PublicKeyCredential
import androidx.credentials.exceptions.ClearCredentialException
import androidx.credentials.exceptions.CreateCredentialException
import androidx.credentials.exceptions.CreateCredentialUnknownException
import androidx.credentials.exceptions.GetCredentialException
import androidx.credentials.exceptions.GetCredentialUnknownException
import androidx.credentials.provider.BeginCreateCredentialRequest
import androidx.credentials.provider.BeginCreateCredentialResponse
import androidx.credentials.provider.BeginCreatePublicKeyCredentialRequest
import androidx.credentials.provider.BeginGetCredentialRequest
import androidx.credentials.provider.BeginGetCredentialResponse
import androidx.credentials.provider.BeginGetPublicKeyCredentialOption
import androidx.credentials.provider.CallingAppInfo
import androidx.credentials.provider.CreateEntry
import androidx.credentials.provider.CredentialProviderService
import androidx.credentials.provider.PendingIntentHandler
import androidx.credentials.provider.ProviderClearCredentialStateRequest
import androidx.credentials.provider.PublicKeyCredentialEntry
import java.security.MessageDigest
import org.json.JSONArray
import org.json.JSONObject

private const val TAG = "BenchPasskeys"
private const val CREATE = "dev.convex.embedded.passkeys.CREATE"
private const val GET = "dev.convex.embedded.passkeys.GET"

/**
 * The bench's credential provider: Credential Manager asks it for a passkey to make or to use, it
 * offers one entry each, and the entry's activity ([Answer]) answers from the shared passkey files
 * ([Passkeys]). The notes app's Credential Manager code is the shipped code throughout.
 */
class Provider : CredentialProviderService() {
    override fun onBeginCreateCredentialRequest(
        request: BeginCreateCredentialRequest,
        cancellationSignal: CancellationSignal,
        callback: OutcomeReceiver<BeginCreateCredentialResponse, CreateCredentialException>,
    ) {
        if (request !is BeginCreatePublicKeyCredentialRequest) {
            return callback.onError(CreateCredentialUnknownException("only passkeys"))
        }
        Log.i(TAG, "passkeys register")
        val entry = CreateEntry.Builder("Bench Passkeys", intent(CREATE, 1)).build()
        callback.onResult(BeginCreateCredentialResponse.Builder().addCreateEntry(entry).build())
    }

    override fun onBeginGetCredentialRequest(
        request: BeginGetCredentialRequest,
        cancellationSignal: CancellationSignal,
        callback: OutcomeReceiver<BeginGetCredentialResponse, GetCredentialException>,
    ) {
        val held = Passkeys(this).all()
        val response = BeginGetCredentialResponse.Builder()
        for (option in request.beginGetCredentialOptions.filterIsInstance<BeginGetPublicKeyCredentialOption>()) {
            val asked = JSONObject(option.requestJson)
            val rpId = asked.optString("rpId")
            val allowed = asked.optJSONArray("allowCredentials")?.let { list ->
                (0 until list.length()).map { list.getJSONObject(it).getString("id") }.toSet()
            }.orEmpty()
            Log.i(TAG, "passkeys list $rpId allowing ${allowed.size}")
            held.filter { it.rpId == rpId && (allowed.isEmpty() || it.id in allowed) }.forEachIndexed { at, each ->
                response.addCredentialEntry(
                    PublicKeyCredentialEntry.Builder(this, each.name, intent(GET, 100 + at, each.id), option).build(),
                )
            }
        }
        callback.onResult(response.build())
    }

    override fun onClearCredentialStateRequest(
        request: ProviderClearCredentialStateRequest,
        cancellationSignal: CancellationSignal,
        callback: OutcomeReceiver<Void?, ClearCredentialException>,
    ) = callback.onResult(null)

    private fun intent(action: String, code: Int, credential: String? = null): PendingIntent =
        PendingIntent.getActivity(
            this,
            code,
            Intent(this, Answer::class.java).setAction(action).putExtra("credential", credential),
            PendingIntent.FLAG_MUTABLE or PendingIntent.FLAG_UPDATE_CURRENT,
        )
}

/** The entry Credential Manager opened: makes the passkey, or signs with the held one, and returns. */
class Answer : Activity() {
    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        val result = Intent()
        val answered = runCatching { if (intent.action == CREATE) create(result) else get(result) }
        answered.exceptionOrNull()?.let { Log.e(TAG, "passkeys refused", it) }
        setResult(if (answered.isSuccess) RESULT_OK else RESULT_CANCELED, result)
        finish()
    }

    private fun create(result: Intent) {
        val request = PendingIntentHandler.retrieveProviderCreateCredentialRequest(intent) ?: error("no request")
        val asked = request.callingRequest as CreatePublicKeyCredentialRequest
        val options = JSONObject(asked.requestJson)
        val user = options.getJSONObject("user")
        val rpId = options.getJSONObject("rp").getString("id")
        val (held, authData) = Passkeys(this).make(rpId, user.getString("id"), user.getString("name"))
        val attestation = Cbor.map(listOf("fmt" to "none", "attStmt" to emptyList<Pair<Any, Any>>(), "authData" to authData))
        val clientData = clientData("webauthn.create", options.getString("challenge"), request.callingAppInfo)
        val response = JSONObject()
            .put("id", held.id).put("rawId", held.id).put("type", "public-key")
            .put("authenticatorAttachment", "platform").put("clientExtensionResults", JSONObject())
            .put(
                "response",
                JSONObject()
                    .put("clientDataJSON", Passkeys.encode(clientData))
                    .put("attestationObject", Passkeys.encode(attestation))
                    .put("transports", JSONArray(listOf("internal", "hybrid"))),
            )
        PendingIntentHandler.setCreateCredentialResponse(result, CreatePublicKeyCredentialResponse(response.toString()))
        Log.i(TAG, "passkeys made ${held.name}")
    }

    private fun get(result: Intent) {
        val request = PendingIntentHandler.retrieveProviderGetCredentialRequest(intent) ?: error("no request")
        val option = request.credentialOptions.filterIsInstance<GetPublicKeyCredentialOption>().first()
        val options = JSONObject(option.requestJson)
        val held = Passkeys(this).all().first { it.id == intent.getStringExtra("credential") }
        val authData = Passkeys.authData(held.rpId, Passkeys.SYNCED)
        val clientData = clientData("webauthn.get", options.getString("challenge"), request.callingAppInfo)
        val digest = MessageDigest.getInstance("SHA-256").digest(clientData)
        val response = JSONObject()
            .put("id", held.id).put("rawId", held.id).put("type", "public-key")
            .put("authenticatorAttachment", "platform").put("clientExtensionResults", JSONObject())
            .put(
                "response",
                JSONObject()
                    .put("clientDataJSON", Passkeys.encode(clientData))
                    .put("authenticatorData", Passkeys.encode(authData))
                    .put("signature", Passkeys.encode(held.sign(authData + digest)))
                    .put("userHandle", held.user),
            )
        PendingIntentHandler.setGetCredentialResponse(result, GetCredentialResponse(PublicKeyCredential(response.toString())))
        Log.i(TAG, "passkeys asserted ${held.name}")
    }

    /**
     * The client data a native app's ceremony carries: its origin is `android:apk-key-hash:` and
     * the SHA-256 of the calling app's signing certificate, which the deployment's `RP_ORIGINS`
     * names (`demos/notes/convex/auth.ts`).
     */
    private fun clientData(type: String, challenge: String, caller: CallingAppInfo): ByteArray {
        val origin = "android:apk-key-hash:" + Passkeys.encode(certificate(caller.signingInfo))
        return JSONObject().put("type", type).put("challenge", challenge).put("origin", origin)
            .put("androidPackageName", caller.packageName).toString().toByteArray()
    }

    private fun certificate(info: SigningInfo): ByteArray {
        val signer = (if (info.hasMultipleSigners()) info.apkContentsSigners else info.signingCertificateHistory).first()
        return MessageDigest.getInstance("SHA-256").digest(signer.toByteArray())
    }
}
