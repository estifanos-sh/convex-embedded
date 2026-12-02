package dev.convex.embedded.notes

import android.content.Context
import android.content.SharedPreferences
import android.util.Base64
import dev.convex.android.AuthProvider
import java.math.BigInteger
import java.security.AlgorithmParameters
import java.security.KeyFactory
import java.security.Signature
import java.security.spec.ECGenParameterSpec
import java.security.spec.ECParameterSpec
import java.security.spec.ECPrivateKeySpec
import kotlinx.serialization.json.buildJsonObject
import kotlinx.serialization.json.put

/**
 * The demo's sign-in, as `demos/notes/lib/signin.ts` signs it for the web: a fixed development
 * key signs a token naming whoever the user says they are, so sign-in works offline and against
 * any deployment the demo runs on. The identity it proves is a name, never an account. The name
 * is kept on the device, so the next launch signs in again by itself.
 */
class SignIn(private val preferences: SharedPreferences) : AuthProvider<String> {
    /** The name the next sign-in names; set before [dev.convex.android.ConvexClientWithAuth.login]. */
    var name: String? = preferences.getString(NAME, null)

    override suspend fun login(context: Context, onIdToken: (String?) -> Unit): Result<String> {
        val chosen = name?.trim()?.takeIf { it.isNotEmpty() } ?: return Result.failure(IllegalArgumentException("Type a name to sign in."))
        preferences.edit().putString(NAME, chosen).apply()
        return Result.success(chosen)
    }

    override suspend fun loginFromCache(onIdToken: (String?) -> Unit): Result<String> =
        name?.let { Result.success(it) } ?: Result.failure(IllegalStateException("No name on this device."))

    override suspend fun logout(context: Context): Result<Void?> {
        preferences.edit().remove(NAME).apply()
        name = null
        return Result.success(null)
    }

    /** A fresh token for [authResult], the signed-in name, signed on the device. */
    override fun extractIdToken(authResult: String): String = token(authResult, System.currentTimeMillis())

    companion object {
        private const val NAME = "name"
        const val ISSUER = "https://demo.convex-embedded.dev"
        private const val AUDIENCE = "convex-embedded-demo"
        private const val KEY_ID = "demo"
        private const val LIFETIME_SECONDS = 24 * 60 * 60

        /** The private half of `lib/signin.ts`'s P-256 key, its `d` in base64url. */
        private const val D = "0aYELDSi-YdtIPa81QlSg2QKER6Au2eHtvLYnsSweLk"

        /** The principal a name signs in as: Convex's `tokenIdentifier` of its token (`convex/lib/access.ts`). */
        fun principal(name: String): String = "$ISSUER|${name.trim().lowercase()}"

        fun token(name: String, now: Long): String {
            val issued = now / 1000
            val header = buildJsonObject {
                put("alg", "ES256")
                put("typ", "JWT")
                put("kid", KEY_ID)
            }
            val claims = buildJsonObject {
                put("iss", ISSUER)
                put("aud", AUDIENCE)
                put("sub", name.trim().lowercase())
                put("name", name.trim())
                put("iat", issued)
                put("exp", issued + LIFETIME_SECONDS)
            }
            val signed = "${encode(header.toString().toByteArray())}.${encode(claims.toString().toByteArray())}"
            val signature = Signature.getInstance("SHA256withECDSA").run {
                initSign(key)
                update(signed.toByteArray())
                sign()
            }
            return "$signed.${encode(raw(signature))}"
        }

        private val key by lazy {
            val curve = AlgorithmParameters.getInstance("EC").run {
                init(ECGenParameterSpec("secp256r1"))
                getParameterSpec(ECParameterSpec::class.java)
            }
            val d = BigInteger(1, Base64.decode(D, Base64.URL_SAFE or Base64.NO_PADDING or Base64.NO_WRAP))
            KeyFactory.getInstance("EC").generatePrivate(ECPrivateKeySpec(d, curve))
        }

        private fun encode(bytes: ByteArray): String =
            Base64.encodeToString(bytes, Base64.URL_SAFE or Base64.NO_PADDING or Base64.NO_WRAP)

        /** A DER `SEQUENCE { r, s }` as the 64 bytes `r ‖ s` a JWT's ES256 signature is. */
        private fun raw(der: ByteArray): ByteArray {
            var at = 2
            if (der[1].toInt() and 0x80 != 0) at += der[1].toInt() and 0x7f
            fun integer(): ByteArray {
                val length = der[at + 1].toInt()
                val value = der.copyOfRange(at + 2, at + 2 + length)
                at += 2 + length
                val trimmed = value.dropWhile { it.toInt() == 0 }.toByteArray()
                return ByteArray(32 - trimmed.size) + trimmed
            }
            return integer() + integer()
        }
    }
}
