package dev.convex.embedded.passkeys

import android.content.Context
import android.util.Base64
import java.io.ByteArrayOutputStream
import java.io.File
import java.math.BigInteger
import java.security.AlgorithmParameters
import java.security.KeyFactory
import java.security.KeyPairGenerator
import java.security.MessageDigest
import java.security.Signature
import java.security.interfaces.ECPrivateKey
import java.security.interfaces.ECPublicKey
import java.security.spec.ECGenParameterSpec
import java.security.spec.ECParameterSpec
import java.security.spec.ECPrivateKeySpec
import org.json.JSONObject

/**
 * The bench's synced passkeys (`packages/embedded/bench/p2p/passkey.ts`): one file a username in
 * this app's `files/passkeys`, which the harness copies in and out with `adb shell run-as`, as
 * Google Password Manager hands one user's passkey to each of their phones. Only the passkey is
 * shared; each device keeps its own device keys.
 */
class Passkeys(context: Context) {
    private val directory = File(context.filesDir, "passkeys").apply { mkdirs() }

    /** One passkey, in the file layout `passkey.ts` reads and writes. */
    class Held(val id: String, val user: String, val name: String, val rpId: String, val key: JSONObject) {
        fun json(): String =
            JSONObject().put("id", id).put("user", user).put("name", name).put("rpId", rpId).put("key", key).toString()

        /** The DER signature of [data] under this passkey's key. */
        fun sign(data: ByteArray): ByteArray {
            val params = AlgorithmParameters.getInstance("EC").apply { init(ECGenParameterSpec("secp256r1")) }
                .getParameterSpec(ECParameterSpec::class.java)
            val d = BigInteger(1, Passkeys.decode(key.getString("d")))
            val private = KeyFactory.getInstance("EC").generatePrivate(ECPrivateKeySpec(d, params))
            return Signature.getInstance("SHA256withECDSA").run {
                initSign(private)
                update(data)
                sign()
            }
        }

        companion object {
            fun decode(text: String): Held? = runCatching {
                val json = JSONObject(text)
                Held(json.getString("id"), json.getString("user"), json.getString("name"), json.getString("rpId"), json.getJSONObject("key"))
            }.getOrNull()
        }
    }

    fun all(): List<Held> =
        directory.listFiles { file -> file.extension == "json" }.orEmpty().mapNotNull { Held.decode(it.readText()) }

    fun write(held: Held) = File(directory, "${held.name}.json").writeText(held.json())

    /** A new P-256 passkey for [name] at [rpId], kept for the user's other devices. */
    fun make(rpId: String, user: String, name: String): Pair<Held, ByteArray> {
        val pair = KeyPairGenerator.getInstance("EC").apply { initialize(ECGenParameterSpec("secp256r1")) }.generateKeyPair()
        val point = pair.public as ECPublicKey
        val x = fixed(point.w.affineX)
        val y = fixed(point.w.affineY)
        val key = JSONObject().put("kty", "EC").put("crv", "P-256").put("x", encode(x)).put("y", encode(y))
            .put("d", encode(fixed((pair.private as ECPrivateKey).s)))
        val credential = ByteArray(16).also { java.security.SecureRandom().nextBytes(it) }
        val held = Held(encode(credential), user, name, rpId, key)
        write(held)
        val cose = Cbor.map(listOf(1L to 2L, 3L to -7L, -1L to 1L, -2L to x, -3L to y))
        val attested = ByteArray(16) + byteArrayOf((credential.size shr 8).toByte(), credential.size.toByte()) + credential + cose
        return held to authData(rpId, SYNCED or ATTESTED) + attested
    }

    companion object {
        /** User present, user verified, backup eligible and backed up: a synced passkey's flags. */
        const val SYNCED = 0x01 or 0x04 or 0x08 or 0x10
        const val ATTESTED = 0x40

        /** The relying party's hash, the flags and a zero counter: a synced passkey keeps no counter. */
        fun authData(rpId: String, flags: Int): ByteArray =
            MessageDigest.getInstance("SHA-256").digest(rpId.toByteArray()) + byteArrayOf(flags.toByte(), 0, 0, 0, 0)

        fun encode(bytes: ByteArray): String = Base64.encodeToString(bytes, Base64.URL_SAFE or Base64.NO_PADDING or Base64.NO_WRAP)

        fun decode(text: String): ByteArray = Base64.decode(text, Base64.URL_SAFE or Base64.NO_PADDING or Base64.NO_WRAP)

        private fun fixed(value: BigInteger): ByteArray = value.toByteArray().takeLast(32).toByteArray().let {
            ByteArray(32 - it.size) + it
        }
    }
}

/** The CBOR (RFC 8949) of the few kinds an attestation object holds. */
object Cbor {
    private fun head(out: ByteArrayOutputStream, major: Int, length: Long) {
        val top = major shl 5
        when {
            length < 24 -> out.write(top or length.toInt())
            length < 0x100 -> { out.write(top or 24); out.write(length.toInt()) }
            else -> { out.write(top or 25); out.write((length shr 8).toInt()); out.write(length.toInt() and 0xff) }
        }
    }

    fun encode(value: Any): ByteArray = ByteArrayOutputStream().also { write(it, value) }.toByteArray()

    fun map(entries: List<Pair<Any, Any>>): ByteArray = encode(entries)

    private fun write(out: ByteArrayOutputStream, value: Any) {
        when (value) {
            is Long -> if (value >= 0) head(out, 0, value) else head(out, 1, -1 - value)
            is String -> value.toByteArray().let { head(out, 3, it.size.toLong()); out.write(it) }
            is ByteArray -> { head(out, 2, value.size.toLong()); out.write(value) }
            is List<*> -> {
                head(out, 5, value.size.toLong())
                for (entry in value) {
                    val (key, item) = entry as Pair<*, *>
                    write(out, key ?: return)
                    write(out, item ?: return)
                }
            }
        }
    }
}
