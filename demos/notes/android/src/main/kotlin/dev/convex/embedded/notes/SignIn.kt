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

data class Account(val user: UserId, val name: String, val token: String)

class SignInRefused(message: String) : Exception(message)

class SignIn(private val preferences: SharedPreferences, private val deployment: String) : AuthProvider<Account> {
    var name: String? = null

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
            val used = try {
                manager.getCredential(context, GetCredentialRequest(listOf(GetPublicKeyCredentialOption(options))))
            } catch (_: GetCredentialCancellationException) {
                throw SignInRefused("The passkey was not used.")
            }
            val response = when (val credential = used.credential) {
                is PublicKeyCredential -> credential.authenticationResponseJson
                else -> throw SignInRefused("The passkey was not used.")
            }
            call("auth:finishSignInWithUsernamePasskey", buildJsonObject { put("response", wire(response, AUTHENTICATION)) })
        }.jsonObject
        if (finished["status"]?.jsonPrimitive?.contentOrNull != "complete") throw SignInRefused(said(finished["userError"]))
        val session = Session.decode(finished["tokens"], chosen) ?: throw SignInRefused("The deployment answered no session.")
        session.write(preferences)
        session.account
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
        name = null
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

        fun said(error: JsonElement?): String =
            when (val code = error.stringField("error")) {
                "USERNAME_TAKEN" -> "That name is taken. Sign in with its passkey, or pick another."
                "INVALID_NAME", "INVALID_USERNAME" -> "Names are letters, digits, dots, dashes and underscores."
                null -> "Sign-in failed."
                else -> "Sign-in failed: $code."
            }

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
