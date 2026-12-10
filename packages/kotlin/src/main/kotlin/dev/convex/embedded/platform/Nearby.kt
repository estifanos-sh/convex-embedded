package dev.convex.embedded.platform

import android.annotation.TargetApi
import android.content.Context
import android.net.ConnectivityManager
import android.net.LinkAddress
import android.net.LinkProperties
import android.net.Network
import android.net.NetworkCapabilities
import android.net.NetworkRequest
import android.net.nsd.NsdManager
import android.net.nsd.NsdServiceInfo
import android.os.Build
import java.net.Inet4Address
import java.net.Inet6Address
import java.net.InetAddress
import java.util.concurrent.Executor

/**
 * The local network's DNS-SD on Android, through the system's responder (`NsdManager`): the
 * endpoint's advertisement and the browse that finds its peers (docs/spec/sync/peers.yaml,
 * Advertised and Book). What the browse finds reaches the core as the `found` and `browsed` inputs
 * Apple's `dns_sd` reports (`crates/host/src/endpoint/discovery.rs`).
 *
 * Only keys this device wants to dial are held: an instance whose TXT names any other key ends
 * its callback and is forgotten, however many instances the network names; one that names a
 * wanted key ends the callback of the instance held for that key on its network, so each wanted
 * key holds one instance a network (docs/spec/sync/peers.yaml, Advertised). The core's `browse`
 * effect moves the wanted set ([browse]): a dropped key's instances end their callbacks, and an
 * added key's instance is asked for by its name, the key's label, on the running browse, which
 * starts only when the set stops being empty and browses nothing when no key is wanted.
 *
 * Nothing here waits on time, and the responder's clocks are the system's. A browse starts when a
 * Wi-Fi or Ethernet network appears, goes, or the set of its addresses changes: a change to an
 * address's flags or lifetimes (a router's advertisement refreshes them) is no change, since
 * [LinkAddress]'s equality counts them; a found instance opens a service-info callback, which
 * reports its addresses and every change to them, and a lost one ends it. Every callback runs on
 * the host's serial thread ([Reports.post]), and [close] is called on it.
 *
 * Browsing needs `registerServiceInfoCallback` (API 34); below it the device advertises and does
 * not browse, since following addresses through `resolveService` would be a second
 * implementation of the browse (docs/spec/sync/peers.yaml, Advertised): such a device is found by
 * its peers and dials them through the relay.
 */
internal class Nearby(private val core: Reports, context: Context, key: ByteArray, port: Int) {
  private val nsd = context.getSystemService(NsdManager::class.java)
  private val connectivity = context.getSystemService(ConnectivityManager::class.java)
  private val own = Label.encode(key)

  private val registration = object : NsdManager.RegistrationListener {
    override fun onServiceRegistered(info: NsdServiceInfo) = Unit
    override fun onRegistrationFailed(info: NsdServiceInfo, errorCode: Int) = Unit
    override fun onServiceUnregistered(info: NsdServiceInfo) = Unit
    override fun onUnregistrationFailed(info: NsdServiceInfo, errorCode: Int) = Unit
  }

  private sealed interface State {
    class Advertised(val browse: Browse?) : State

    object Ended : State
  }

  private sealed interface Phase {
    object Idle : Phase

    class Started(val listener: NsdManager.DiscoveryListener) : Phase

    object Closed : Phase
  }

  private sealed interface Name {
    data object Unknown : Name

    class Known(val label: String, val addresses: List<Pair<InetAddress, Int>>) : Name
  }

  private var state: State =
    State.Advertised(if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.UPSIDE_DOWN_CAKE) Browse() else null)

  init {
    val advertised = NsdServiceInfo().apply {
      serviceName = own
      serviceType = SERVICE
      this.port = port
      setAttribute("k", own)
    }
    nsd.registerService(advertised, NsdManager.PROTOCOL_DNS_SD, registration)
    (state as? State.Advertised)?.browse?.open()
  }

  /** The core's `browse` effect: the keys of [add] are wanted and those of [drop] no more, 32 bytes each. */
  fun browse(add: ByteArray, drop: ByteArray) {
    (state as? State.Advertised)?.browse?.move(labels(add), labels(drop))
  }

  private fun labels(keys: ByteArray): Set<String> =
    (0 until keys.size / 32).mapTo(HashSet()) { Label.encode(keys.copyOfRange(it * 32, it * 32 + 32)) }

  /** Ends the advertisement and the browse, on the device's thread. */
  fun close() {
    val now = state as? State.Advertised ?: return
    state = State.Ended
    now.browse?.close()
    ended { nsd.unregisterService(registration) }
  }

  /** The browse, the instances it found and the networks it runs on. */
  @TargetApi(Build.VERSION_CODES.UPSIDE_DOWN_CAKE)
  private inner class Browse {
    private val executor = core.executor

    private var phase: Phase = Phase.Idle
    /** Each network's addresses, whose change starts the browse again. */
    private val links = HashMap<Network, Set<InetAddress>>()
    private val instances = HashMap<String, Instance>()
    /** The instances naming each key, by its label. */
    private val keys = HashMap<String, MutableSet<Instance>>()
    private val reported = HashMap<String, List<Pair<InetAddress, Int>>>()
    /** The labels of the keys this device wants to dial, the only ones held. */
    private var wanted: Set<String> = emptySet()

    private val networks = object : ConnectivityManager.NetworkCallback() {
      override fun onLinkPropertiesChanged(network: Network, properties: LinkProperties) {
        val addresses = properties.linkAddresses.mapTo(HashSet(), LinkAddress::getAddress)
        core.post {
          if (phase !is Phase.Closed && links.put(network, addresses) != addresses) restart()
        }
      }

      override fun onLost(network: Network) {
        core.post {
          if (phase !is Phase.Closed && links.remove(network) != null) restart()
        }
      }
    }

    fun open() {
      val request = NetworkRequest.Builder()
        .removeCapability(NetworkCapabilities.NET_CAPABILITY_INTERNET)
        .addTransportType(NetworkCapabilities.TRANSPORT_WIFI)
        .addTransportType(NetworkCapabilities.TRANSPORT_ETHERNET)
        .build()
      connectivity.registerNetworkCallback(request, networks)
    }

    fun close() {
      ended { connectivity.unregisterNetworkCallback(networks) }
      stop()
      phase = Phase.Closed
    }

    fun move(add: Set<String>, drop: Set<String>) {
      for (label in drop) {
        keys[label]?.toList()?.forEach(::forget)
        report(label)
      }
      val running = phase is Phase.Started
      wanted = wanted - drop + add
      if (links.isEmpty()) return
      if (!running || wanted.isEmpty()) return restart()
      for (label in add - own) ask(label)
    }

    /** Follows the instance named [label] on the running browse, as a found one is followed. */
    private fun ask(label: String) {
      val info = NsdServiceInfo().apply {
        serviceName = label
        serviceType = SERVICE
      }
      val named = name(info)
      if (named in instances) return
      val instance = Instance(named, null)
      instances[named] = instance
      try {
        nsd.registerServiceInfoCallback(info, executor, instance)
      } catch (error: IllegalArgumentException) {
        instances.remove(named)
      }
    }

    /** Ends the browse and every instance's callback, then browses again: `browsed` first. */
    private fun restart() {
      stop()
      core.browsed()
      if (links.isEmpty() || wanted.isEmpty()) return
      val made = Listener()
      phase = Phase.Started(made)
      nsd.discoverServices(SERVICE, NsdManager.PROTOCOL_DNS_SD, made)
    }

    private fun stop() {
      (phase as? Phase.Started)?.let { ended { nsd.stopServiceDiscovery(it.listener) } }
      if (phase is Phase.Started) phase = Phase.Idle
      for (instance in instances.values) ended { nsd.unregisterServiceInfoCallback(instance) }
      instances.clear()
      keys.clear()
      reported.clear()
    }

    private inner class Listener : NsdManager.DiscoveryListener {
      override fun onServiceFound(info: NsdServiceInfo) {
        core.post { if ((phase as? Phase.Started)?.listener === this@Listener) found(info) }
      }

      override fun onServiceLost(info: NsdServiceInfo) {
        core.post { if ((phase as? Phase.Started)?.listener === this@Listener) lost(info) }
      }

      override fun onStartDiscoveryFailed(serviceType: String, errorCode: Int) {
        core.post { if ((phase as? Phase.Started)?.listener === this@Listener) phase = Phase.Idle }
      }

      override fun onDiscoveryStarted(serviceType: String) = Unit
      override fun onDiscoveryStopped(serviceType: String) = Unit
      override fun onStopDiscoveryFailed(serviceType: String, errorCode: Int) = Unit
    }

    /** An instance by its name and the network it was found on. */
    private fun name(info: NsdServiceInfo): String = "${info.serviceName}/${info.network}"

    private fun found(info: NsdServiceInfo) {
      val named = name(info)
      if (named in instances) return
      val instance = Instance(named, info.network)
      instances[named] = instance
      try {
        nsd.registerServiceInfoCallback(info, executor, instance)
      } catch (error: IllegalArgumentException) {
        instances.remove(named)
      }
    }

    private fun lost(info: NsdServiceInfo) {
      val instance = instances[name(info)] ?: return
      forget(instance)
      instance.label?.let(::report)
    }

    /** Ends [instance]'s callback and forgets it, its key's addresses reported by the caller. */
    private fun forget(instance: Instance) {
      instances.remove(instance.named)
      ended { nsd.unregisterServiceInfoCallback(instance) }
      instance.label?.let { keys[it]?.remove(instance) }
    }

    /** One instance the browse found on one network, and what its service-info callback last said. */
    private inner class Instance(val named: String, val network: Network?) : NsdManager.ServiceInfoCallback {
      var name: Name = Name.Unknown

      val label: String? get() = (name as? Name.Known)?.label

      val addresses: List<Pair<InetAddress, Int>> get() = (name as? Name.Known)?.addresses.orEmpty()

      private val live: Boolean get() = instances[named] === this

      override fun onServiceUpdated(info: NsdServiceInfo) {
        if (!live) return
        val label = info.attributes.entries
          .firstOrNull { it.key.equals("k", ignoreCase = true) }
          ?.value
          ?.decodeToString()
          ?.lowercase()
          ?.takeIf { Label.decode(it) != null && it != own }
        val was = this.label
        if (label == null || label !in wanted) {
          forget(this)
          was?.let(::report)
          return
        }
        name = Name.Known(label, info.hostAddresses.filter(::usable).map { it to info.port })
        if (was != label) {
          was?.let { keys[it]?.remove(this) }
          val held = keys.getOrPut(label) { HashSet() }
          held.firstOrNull { it.network == network }?.let(::forget)
          held.add(this)
          was?.let(::report)
        }
        report(label)
      }

      override fun onServiceLost() {
        val known = name as? Name.Known
        if (!live || known == null) return
        name = Name.Known(known.label, emptyList())
        report(known.label)
      }

      override fun onServiceInfoCallbackRegistrationFailed(errorCode: Int) {
        if (live) instances.remove(named)
      }

      override fun onServiceInfoCallbackUnregistered() = Unit
    }

    /** Hands the core where `label`'s key answers when that moved: every address of its instances. */
    private fun report(label: String) {
      val key = Label.decode(label) ?: return
      val addresses = keys[label].orEmpty().flatMap { it.addresses }.distinct()
      if ((reported[label] ?: emptyList()) == addresses) return
      if (addresses.isEmpty()) reported.remove(label) else reported[label] = addresses
      if (keys[label].isNullOrEmpty()) keys.remove(label)
      core.found(key, Addresses.encode(addresses))
    }
  }

  companion object {
    private const val SERVICE = "_convex-embedded._udp"

    /** Whether a dial can use `address`: not unspecified, multicast, or IPv6 link-local. */
    private fun usable(address: InetAddress): Boolean =
      !address.isAnyLocalAddress && !address.isMulticastAddress && !(address is Inet6Address && address.isLinkLocalAddress)

    /** Runs `end` on a listener the system may already have dropped, which it refuses. */
    private inline fun ended(end: () -> Unit) {
      try {
        end()
      } catch (error: IllegalArgumentException) {
        Unit
      }
    }
  }
}

/** What the browse needs of the host that owns the store's core: its serial thread and the two inputs the browse gives it. */
internal interface Reports {
  /** Runs callbacks of the system's responder, on the thread every other call into [Nearby] is made on. */
  val executor: Executor

  /** Runs [work] on that thread, after what was posted before it. */
  fun post(work: () -> Unit)

  /** The addresses [key] answers at now, as [Addresses] encodes them; none when it has none. */
  fun found(key: ByteArray, addresses: ByteArray)

  /** The browse started again: every address reported before it is forgotten. */
  fun browsed()
}

/** A key as its DNS label: RFC 4648's extended hex alphabet, lowercase, 52 characters. */
internal object Label {
  private const val ALPHABET = "0123456789abcdefghijklmnopqrstuv"

  fun encode(key: ByteArray): String {
    val label = StringBuilder(52)
    var bits = 0
    var held = 0
    for (byte in key) {
      bits = (bits shl 8) or (byte.toInt() and 0xff)
      held += 8
      while (held >= 5) {
        held -= 5
        label.append(ALPHABET[(bits shr held) and 31])
      }
    }
    if (held > 0) label.append(ALPHABET[(bits shl (5 - held)) and 31])
    return label.toString()
  }

  /** The 32-byte key `label` spells, null for any other text. */
  fun decode(label: String): ByteArray? {
    if (label.length != 52) return null
    val key = ByteArray(32)
    var bits = 0
    var held = 0
    var at = 0
    for (symbol in label) {
      val value = ALPHABET.indexOf(symbol)
      if (value < 0) return null
      bits = (bits shl 5) or value
      held += 5
      if (held >= 8) {
        held -= 8
        key[at++] = (bits shr held).toByte()
      }
    }
    return if (at == 32 && bits and ((1 shl held) - 1) == 0) key else null
  }
}

/** Addresses as the book carries them: each 16 bytes of IPv6, an IPv4 address mapped, and a big-endian port. */
internal object Addresses {
  fun encode(addresses: List<Pair<InetAddress, Int>>): ByteArray {
    val packed = ByteArray(addresses.size * 18)
    for ((index, address) in addresses.withIndex()) {
      val (ip, port) = address
      val at = index * 18
      when (ip) {
        is Inet4Address -> {
          packed[at + 10] = 0xff.toByte()
          packed[at + 11] = 0xff.toByte()
          ip.address.copyInto(packed, at + 12)
        }
        else -> ip.address.copyInto(packed, at)
      }
      packed[at + 16] = (port shr 8).toByte()
      packed[at + 17] = port.toByte()
    }
    return packed
  }
}
