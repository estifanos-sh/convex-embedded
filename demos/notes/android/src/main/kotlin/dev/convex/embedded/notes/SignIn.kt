package dev.convex.embedded.notes

import android.content.Context
import android.content.SharedPreferences
import androidx.credentials.CreatePublicKeyCredentialRequest
import androidx.credentials.CreatePublicKeyCredentialResponse
import androidx.credentials.CredentialManager
import androidx.credentials.GetCredentialRequest
import androidx.credentials.GetPublicKeyCredentialOption
import androidx.credentials.PublicKeyCredential
import androidx.credentials.SignalUnknownCredentialRequest
import androidx.credentials.exceptions.CreateCredentialCancellationException
import androidx.credentials.exceptions.GetCredentialCancellationException
import androidx.credentials.exceptions.publickeycredential.SignalCredentialStateException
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
import kotlinx.serialization.json.JsonPrimitive
import kotlinx.serialization.json.buildJsonObject
import kotlinx.serialization.json.contentOrNull
import kotlinx.serialization.json.doubleOrNull
import kotlinx.serialization.json.jsonObject
import kotlinx.serialization.json.jsonPrimitive
import kotlinx.serialization.json.put

data class Account(val user: UserId, val name: String, val token: String)

class SignInRefused(val failure: Failure) : Exception(failure.message) {
    constructor(message: String) : this(Failure.Said(message))
}

/** What a sign-in asks for: a typed name's passkey, or a new account's; or a passkey chosen in the field's suggestions. */
sealed interface Asked {
    /** What the field shows while it runs. */
    val draft: String

    data class Named(val name: String) : Asked {
        override val draft: String
            get() = name
    }

    /** A passkey chosen from the username field's suggestions: its assertion on `options`, whose credential names the account. */
    data class Picked(val response: String, val options: String, override val draft: String) : Asked
}

class SignIn(private val preferences: SharedPreferences, private val deployment: String) : AuthProvider<Account> {
    var asked: Asked? = null

    val remembered: Boolean
        get() = preferences.contains(SESSION)

    override suspend fun login(context: Context, onIdToken: (String?) -> Unit): Result<Account> = attempt {
        val chosen = when (val now = asked) {
            is Asked.Picked -> return@attempt finish(finishAssertion(context, now.options, now.response), null)
            is Asked.Named -> now.name
            null -> throw SignInRefused("Type a username to sign in.")
        }
        val start = call("auth:startSignInWithUsernamePasskey", buildJsonObject { put("username", chosen) }).jsonObject
        if (start["success"]?.jsonPrimitive?.contentOrNull != "true") throw refusal(start["userError"])
        val options = start["options"]?.toString() ?: throw SignInRefused("The deployment's passkey options are missing.")
        val manager = CredentialManager.create(context)
        val finished = if (start["step"]?.jsonPrimitive?.contentOrNull == "register") {
            val made = try {
                manager.createCredential(context, CreatePublicKeyCredentialRequest(options))
            } catch (_: CreateCredentialCancellationException) {
                throw SignInRefused("The passkey was not made.")
            }
            val response = when (made) {
                is CreatePublicKeyCredentialResponse -> made.registrationResponseJson
                else -> throw SignInRefused("The passkey was not made.")
            }
            call(
                "auth:finishSignUpWithUsernamePasskey",
                buildJsonObject {
                    put("username", chosen)
                    put("response", wire(response, REGISTRATION))
                },
            )
        } else {
            // The request iOS makes: no allow list, so every provider's passkey for `RP_ID` is
            // offered at once. The challenge stays bound to the typed name's user, so the
            // deployment still refuses another account's passkey.
            val open = JsonObject(start["options"]?.jsonObject.orEmpty() - "allowCredentials").toString()
            val used = try {
                manager.getCredential(context, GetCredentialRequest(listOf(GetPublicKeyCredentialOption(open))))
            } catch (_: GetCredentialCancellationException) {
                throw SignInRefused("The passkey was not used.")
            }
            val response = when (val credential = used.credential) {
                is PublicKeyCredential -> credential.authenticationResponseJson
                else -> throw SignInRefused("The passkey was not used.")
            }
            finishAssertion(context, options, response)
        }
        finish(finished, chosen)
    }

    /**
     * The `finish` mutation on an assertion made on `options`. A passkey the deployment has no
     * account for is signalled unknown to the provider holding it, which stops offering it. The
     * signal is advice the provider may act on, and a failed one leaves the sign-in where it is.
     */
    private suspend fun finishAssertion(context: Context, options: String, response: String): JsonElement {
        val finished = call("auth:finishSignInWithUsernamePasskey", buildJsonObject { put("response", wire(response, AUTHENTICATION)) })
        val rp = Json.parseToJsonElement(options).stringField("rpId")
        val credential = Json.parseToJsonElement(response).stringField("rawId")
        if (finished.jsonObject["userError"].stringField("error") == "UNKNOWN_CREDENTIAL" && rp != null && credential != null) {
            val signal = buildJsonObject {
                put("rpId", rp)
                put("credentialId", credential)
            }
            try {
                CredentialManager.create(context).signalCredentialState(SignalUnknownCredentialRequest(signal.toString()))
            } catch (_: SignalCredentialStateException) {
            }
        }
        return finished
    }

    /**
     * The request the username field offers among its suggestions (Android 15+): an assertion on
     * the deployment's challenge bound to no user, so the passkey chosen names the account.
     */
    suspend fun autofill(): String =
        call("auth:startAutofillSignInWithUsernamePasskey", JsonObject(emptyMap())).jsonObject["options"]?.toString()
            ?: throw SignInRefused("The deployment's passkey options are missing.")

    /** The session a `finish` mutation answered, kept; a chosen passkey's account is named by the deployment. */
    private fun finish(answer: JsonElement, typed: String?): Account {
        val finished = answer.jsonObject
        if (finished["status"]?.jsonPrimitive?.contentOrNull != "complete") throw refusal(finished["userError"])
        val name = typed ?: finished.stringField("username").orEmpty()
        val session = Session.decode(finished["tokens"], name) ?: throw SignInRefused("The deployment answered no session.")
        session.write(preferences)
        return session.account
    }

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
        asked = null
        null
    }

    override fun extractIdToken(authResult: Account): String = authResult.token

    private suspend fun call(path: String, args: JsonObject): JsonElement = withContext(Dispatchers.IO) {
        val connection = when (val opened = URL("${deployment.trimEnd('/')}/api/mutation").openConnection()) {
            is HttpURLConnection -> opened
            else -> throw IOException("Expected HTTP deployment URL")
        }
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
                throw SignInRefused("The server refused the sign-in. Try again.")
            }
            reply["value"] ?: throw SignInRefused("The deployment answered nothing.")
        } finally {
            connection.disconnect()
        }
    }

    private class Session(val user: UserId, val name: String, val accessToken: String, val refreshToken: String) {
        val account: Account
            get() = Account(user, name, accessToken)

        fun write(preferences: SharedPreferences) {
            val stored = buildJsonObject {
                put("user", user.raw)
                put("name", name)
                put("accessToken", accessToken)
                put("refreshToken", refreshToken)
            }
            preferences.edit().putString(SESSION, stored.toString()).apply()
        }

        companion object {
            fun decode(tokens: JsonElement?, name: String): Session? {
                val userId = tokens.stringField("userId") ?: return null
                val accessToken = tokens.stringField("accessToken") ?: return null
                val refreshToken = tokens.stringField("refreshToken") ?: return null
                return Session(UserId(userId), name, accessToken, refreshToken)
            }

            fun read(preferences: SharedPreferences): Session? {
                val parsed = preferences.getString(SESSION, null)?.let {
                    runCatching { Json.parseToJsonElement(it) }.getOrNull()
                } ?: return null
                val user = parsed.stringField("user") ?: return null
                val name = parsed.stringField("name") ?: return null
                val accessToken = parsed.stringField("accessToken") ?: return null
                val refreshToken = parsed.stringField("refreshToken") ?: return null
                return Session(UserId(user), name, accessToken, refreshToken)
            }
        }
    }

    private companion object {
        const val SESSION = "session"
        val REGISTRATION = setOf("clientDataJSON", "attestationObject", "transports")
        val AUTHENTICATION = setOf("clientDataJSON", "authenticatorData", "signature", "userHandle")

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

        /**
         * A `userError` as the form takes it, said in the web app's words
         * (demos/notes/lib/passkey.ts), a code it has none for only under Details.
         */
        fun refusal(error: JsonElement?): Exception =
            when (val code = error.stringField("error")) {
                "UNKNOWN_CREDENTIAL" -> SignInRefused("This passkey isn’t registered here.")
                "USERNAME_TOO_SHORT" -> SignInRefused("A username has at least ${count(error, "minimumLength")} characters.")
                "USERNAME_TOO_LONG" -> SignInRefused("A username has at most ${count(error, "maximumLength")} characters.")
                "USERNAME_HAS_SURROUNDING_WHITESPACE" -> SignInRefused("A username can’t start or end with a space.")
                "USERNAME_HAS_INVALID_CHARACTERS" -> SignInRefused("That username has characters a username can’t have.")
                "USERNAME_TAKEN" -> SignInRefused("That username was just taken. Try another one.")
                "CHALLENGE_EXPIRED" -> SignInRefused("Signing in took too long. Try again.")
                "PROTOCOL_ERROR" -> SignInRefused("This passkey request couldn’t be verified. Try again.")
                else -> SignInRefused(Failure.Unsaid(code))
            }

        fun count(error: JsonElement?, key: String): Int =
            ((error as? JsonObject)?.get(key) as? JsonPrimitive)?.doubleOrNull?.toInt() ?: 0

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
