package dev.convex.embedded.notes

import android.app.Activity
import android.nfc.NfcAdapter
import android.nfc.Tag
import android.nfc.cardemulation.HostApduService
import android.nfc.tech.IsoDep
import android.os.Bundle
import java.io.IOException

/**
 * Holding two phones together (`docs/spec/sync/keys.yaml`, Approved): the phone waiting to be
 * added answers an ISO-DEP read of this app's AID with its request text, and the phone already
 * added reads it in reader mode and opens the approval sheet, as a scanned code does. It answers
 * only while the Add this phone screen shows the same text as a code, on an unlocked screen, so
 * the field discloses nothing the screen does not.
 */
class Tap : HostApduService() {
    override fun processCommandApdu(command: ByteArray, extras: Bundle?): ByteArray {
        val workspace = (application as NotesApplication).app.workspace
        val request = workspace?.keys?.value?.request?.takeIf { workspace.route == Route.Locked }
        if (!command.contentEquals(SELECT) || request == null) return MISSING
        return request.toByteArray(Charsets.US_ASCII) + DONE
    }

    override fun onDeactivated(reason: Int) = Unit

    companion object {
        /** A proprietary AID: F0 then "NOTES". Its registration is `res/xml/tap.xml`. */
        private val AID = byteArrayOf(0xF0.toByte(), 0x4E, 0x4F, 0x54, 0x45, 0x53)
        val SELECT = byteArrayOf(0x00, 0xA4.toByte(), 0x04, 0x00, AID.size.toByte()) + AID + byteArrayOf(0x00)
        val DONE = byteArrayOf(0x90.toByte(), 0x00)
        private val MISSING = byteArrayOf(0x6A, 0x82.toByte())
    }
}

/**
 * The reading side, on while the activity is resumed and this phone holds the keys: a request
 * read from a phone held against it goes to [read] on the main thread.
 */
class Reader(private val activity: Activity, private val read: (String) -> Unit) : NfcAdapter.ReaderCallback {
    private val adapter: NfcAdapter? = NfcAdapter.getDefaultAdapter(activity)

    fun open() {
        adapter?.enableReaderMode(activity, this, NfcAdapter.FLAG_READER_NFC_A or NfcAdapter.FLAG_READER_SKIP_NDEF_CHECK, null)
    }

    fun close() {
        adapter?.disableReaderMode(activity)
    }

    override fun onTagDiscovered(tag: Tag) {
        val iso = IsoDep.get(tag) ?: return
        val answer = try {
            iso.use {
                it.connect()
                it.transceive(Tap.SELECT)
            }
        } catch (_: IOException) {
            return
        }
        if (answer.size <= Tap.DONE.size || !answer.copyOfRange(answer.size - 2, answer.size).contentEquals(Tap.DONE)) return
        val text = String(answer, 0, answer.size - 2, Charsets.US_ASCII)
        if (Sigil.device(text) != null) activity.runOnUiThread { read(text) }
    }
}
