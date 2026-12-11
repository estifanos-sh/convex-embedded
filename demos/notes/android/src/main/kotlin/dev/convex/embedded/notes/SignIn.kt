package dev.convex.embedded.notes

import android.content.Context
import android.content.SharedPreferences
import androidx.credentials.CreatePublicKeyCredentialRequest
import androidx.credentials.CreatePublicKeyCredentialResponse
import androidx.credentials.CredentialManager
import androidx.credentials.GetCredentialRequest
import androidx.credentials.GetPublicKeyCredentialOption
import androidx.credentials.PublicKeyCredential
import androidx.credentials.exceptions.CreateCredentialCancellationException
import androidx.credentials.exceptions.GetCredentialCancellationException
import dev.convex.android.AuthProvider
import java.io.IOException
import java.net.HttpURLConnection
import java.net.URL
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.JsonElement
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.buildJsonObject
import kotlinx.serialization.json.contentOrNull
import kotlinx.serialization.json.jsonObject
import kotlinx.serialization.json.jsonPrimitive
import kotlinx.serialization.json.put

/** A signed-in Convex Auth user: their id, the name they signed up with, and the session's access token. */
data class Account(val user: String, val name: String, val token: String)

/** A sign-in refused for a reason a person can act on. */
class SignInRefused(message: String) : Exception(message)

/**
 * Convex Auth's username and passkey sign-in (`convex/auth.ts`), its ceremonies Credential
 * Manager's: the deployment's `start` mutation says whether the name is new, the system's passkey
 * sheet makes or uses a passkey for the deployment's `RP_ID` (this app's asset links), and the
 * `finish` mutation answers the session. The session is kept on the device, so a launch, and a
 * launch offline, signs in again with no ceremony; a forced fetch refreshes it.
 */
class SignIn(private val preferences: SharedPreferences, private val deployment: String) : AuthProvider<Account> {
    /** The name the next sign-in signs in or up as; set before [dev.convex.android.ConvexClientWithAuth.login]. */
    var name: String? = null

    /** Whether this device holds a session, until it signs out. */
    val remembered: Boolean
        get() = preferences.contains(SESSION)

    override suspend fun login(context: Context, onIdToken: (String?) -> Unit): Result<Account> = attempt {
        val chosen = name?.trim()?.takeIf { it.isNotEmpty() } ?: throw SignInRefused("Type a username to sign in.")
        val start = call("auth:startSignInWithUsernamePasskey", buildJsonObject { put("username", chosen) }).jsonObject
        if (start["success"]?.jsonPrimitive?.contentOrNull != "true") throw SignInRefused(said(start["userError"]))
        val options = start["options"]?.toString() ?: throw SignInRefused("The deployment's passkey options are missing.")
        val manager = CredentialManager.create(context)
        val finished = if (start["step"]?.jsonPrimitive?.contentOrNull == "register") {
            val made = try {
                manager.createCredential(context, CreatePublicKeyCredentialRequest(options))
            } catch (_: CreateCredentialCancellationException) {
                throw SignInRefused("The passkey was not made.")
            }
            val response = (made as? CreatePublicKeyCredentialResponse)?.registrationResponseJson
                ?: throw SignInRefused("The passkey was not made.")
            call(
                "auth:finishSignUpWithUsernamePasskey",
                buildJsonObject {
                    put("username", chosen)
                    put("response", wire(response, REGISTRATION))
                },
            )
        } else {
            val used = try {
                manager.getCredential(context, GetCredentialRequest(listOf(GetPublicKeyCredentialOption(options))))
            } catch (_: GetCredentialCancellationException) {
                throw SignInRefused("The passkey was not used.")
            }
            val response = (used.credential as? PublicKeyCredential)?.authenticationResponseJson
                ?: throw SignInRefused("The passkey was not used.")
            call("auth:finishSignInWithUsernamePasskey", buildJsonObject { put("response", wire(response, AUTHENTICATION)) })
        }.jsonObject
        if (finished["status"]?.jsonPrimitive?.contentOrNull != "complete") throw SignInRefused(said(finished["userError"]))
        val session = Session.decode(finished["tokens"], chosen) ?: throw SignInRefused("The deployment answered no session.")
        session.write(preferences)
        session.account
    }

    /**
     * The session this device holds, refreshed: a rotated session replaces it, a session the
     * deployment no longer has signs out, and a deployment out of reach keeps the one held, whose
     * writes wait until a later refresh reaches it.
     */
    override suspend fun loginFromCache(onIdToken: (String?) -> Unit): Result<Account> = attempt {
        val held = Session.read(preferences) ?: throw SignInRefused("Nobody is signed in on this device.")
        val answer = try {
            call("auth:refreshSession", buildJsonObject { put("refreshToken", held.refreshToken) }).jsonObject
        } catch (_: IOException) {
            return@attempt held.account
        }
        val fresh = if (answer["kind"]?.jsonPrimitive?.contentOrNull == "rotated") Session.decode(answer["tokens"], held.name) else null
        if (fresh == null) {
            preferences.edit().remove(SESSION).apply()
            throw SignInRefused("This device's session ended. Sign in again.")
        }
        fresh.write(preferences)
        fresh.account
    }

    override suspend fun logout(context: Context): Result<Void?> = attempt {
        Session.read(preferences)?.let { held ->
            try {
                call("auth:signOut", buildJsonObject { put("refreshToken", held.refreshToken) })
            } catch (_: IOException) {
            }
        }
        preferences.edit().remove(SESSION).apply()
        name = null
        null
    }

    override fun extractIdToken(authResult: Account): String = authResult.token

    /**
     * A public mutation through the deployment's HTTP API, as Convex Auth's own clients call its
     * sign-in mutations: they answer before the client's socket holds a token.
     */
    private suspend fun call(path: String, args: JsonObject): JsonElement = withContext(Dispatchers.IO) {
        val connection = URL("${deployment.trimEnd('/')}/api/mutation").openConnection() as HttpURLConnection
        try {
            connection.requestMethod = "POST"
            connection.doOutput = true
            connection.setRequestProperty("Content-Type", "application/json")
            val body = buildJsonObject {
                put("path", path)
                put("args", args)
                put("format", "json")
            }
            connection.outputStream.use { it.write(body.toString().toByteArray()) }
            val stream = if (connection.responseCode < 400) connection.inputStream else connection.errorStream
            val reply = Json.parseToJsonElement(stream.bufferedReader().use { it.readText() }).jsonObject
            if (reply["status"]?.jsonPrimitive?.contentOrNull != "success") {
                throw SignInRefused(reply["errorMessage"]?.jsonPrimitive?.contentOrNull ?: "The deployment refused the sign-in.")
            }
            reply["value"] ?: throw SignInRefused("The deployment answered nothing.")
        } finally {
            connection.disconnect()
        }
    }

    /** The session Convex Auth minted, as the device keeps it. */
    private class Session(val user: String, val name: String, val accessToken: String, val refreshToken: String) {
        val account: Account
            get() = Account(user, name, accessToken)

        fun write(preferences: SharedPreferences) {
            val stored = buildJsonObject {
                put("user", user)
                put("name", name)
                put("accessToken", accessToken)
                put("refreshToken", refreshToken)
            }
            preferences.edit().putString(SESSION, stored.toString()).apply()
        }

        companion object {
            fun decode(tokens: JsonElement?, name: String): Session? {
                val fields = tokens as? JsonObject ?: return null
                return Session(
                    fields["userId"]?.jsonPrimitive?.contentOrNull ?: return null,
                    name,
                    fields["accessToken"]?.jsonPrimitive?.contentOrNull ?: return null,
                    fields["refreshToken"]?.jsonPrimitive?.contentOrNull ?: return null,
                )
            }

            fun read(preferences: SharedPreferences): Session? {
                val fields = preferences.getString(SESSION, null)?.let { Json.parseToJsonElement(it) } as? JsonObject ?: return null
                return Session(
                    fields["user"]?.jsonPrimitive?.contentOrNull ?: return null,
                    fields["name"]?.jsonPrimitive?.contentOrNull ?: return null,
                    fields["accessToken"]?.jsonPrimitive?.contentOrNull ?: return null,
                    fields["refreshToken"]?.jsonPrimitive?.contentOrNull ?: return null,
                )
            }
        }
    }

    private companion object {
        const val SESSION = "session"

        /** The fields of a registration response Convex Auth's `vRegistrationResponseJSON` takes. */
        val REGISTRATION = setOf("clientDataJSON", "attestationObject", "transports")

        /** The fields of an assertion Convex Auth's `vAuthenticationResponseJSON` takes. */
        val AUTHENTICATION = setOf("clientDataJSON", "authenticatorData", "signature", "userHandle")

        /**
         * Credential Manager's response JSON with only the fields the finish mutation's validator
         * names: it adds convenience fields (`authenticatorAttachment`, `publicKey`, ...) the exact
         * validator refuses, and the options ask no extension.
         */
        fun wire(json: String, kept: Set<String>): JsonObject {
            val whole = Json.parseToJsonElement(json).jsonObject
            val response = whole["response"]?.jsonObject.orEmpty().filterKeys { it in kept }
            return buildJsonObject {
                whole["id"]?.let { put("id", it) }
                whole["rawId"]?.let { put("rawId", it) }
                put("type", "public-key")
                put("clientExtensionResults", JsonObject(emptyMap()))
                put("response", JsonObject(response))
            }
        }

        /** What a `userError` says to a person. */
        fun said(error: JsonElement?): String =
            when (val code = (error as? JsonObject)?.get("error")?.jsonPrimitive?.contentOrNull) {
                "USERNAME_TAKEN" -> "That name is taken. Sign in with its passkey, or pick another."
                "INVALID_NAME", "INVALID_USERNAME" -> "Names are letters, digits, dots, dashes and underscores."
                null -> "Sign-in failed."
                else -> "Sign-in failed: $code."
            }

        /** [work]'s value, or its failure; a cancellation still cancels. */
        suspend fun <T> attempt(work: suspend () -> T): Result<T> =
            try {
                Result.success(work())
            } catch (error: CancellationException) {
                throw error
            } catch (error: Exception) {
                Result.failure(error)
            }
    }
}
