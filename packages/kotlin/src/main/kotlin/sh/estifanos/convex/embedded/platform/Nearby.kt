package sh.estifanos.convex.embedded.platform

import android.Manifest
import android.annotation.TargetApi
import android.content.Context
import android.content.pm.PackageManager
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

/// docs/spec/runtime/kotlin.yaml, Browsed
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

  /// docs/spec/runtime/kotlin.yaml, Browsed
  fun browse(add: ByteArray, drop: ByteArray) {
    (state as? State.Advertised)?.browse?.move(labels(add), labels(drop))
  }

  private fun labels(keys: ByteArray): Set<String> =
    (0 until keys.size / 32).mapTo(HashSet()) { Label.encode(keys.copyOfRange(it * 32, it * 32 + 32)) }

  /// docs/spec/runtime/kotlin.yaml, Browsed
  fun close() {
    val now = state as? State.Advertised ?: return
    state = State.Ended
    now.browse?.close()
    ended { nsd.unregisterService(registration) }
  }

  /// docs/spec/runtime/kotlin.yaml, Browsed
  @TargetApi(Build.VERSION_CODES.UPSIDE_DOWN_CAKE)
  private inner class Browse {
    private val executor = core.executor

    private var phase: Phase = Phase.Idle
    /// docs/spec/runtime/kotlin.yaml, Browsed
    private val links = HashMap<Network, Set<InetAddress>>()
    private val instances = HashMap<String, Instance>()
    /// docs/spec/runtime/kotlin.yaml, Browsed
    private val keys = HashMap<String, MutableSet<Instance>>()
    private val reported = HashMap<String, List<Pair<InetAddress, Int>>>()
    /// docs/spec/runtime/kotlin.yaml, Browsed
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

    /// docs/spec/runtime/kotlin.yaml, Browsed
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

    /// docs/spec/runtime/kotlin.yaml, Browsed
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

    /// docs/spec/runtime/kotlin.yaml, Browsed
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

    /// docs/spec/runtime/kotlin.yaml, Browsed
    private fun forget(instance: Instance) {
      instances.remove(instance.named)
      ended { nsd.unregisterServiceInfoCallback(instance) }
      instance.label?.let { keys[it]?.remove(instance) }
    }

    /// docs/spec/runtime/kotlin.yaml, Browsed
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

    /// docs/spec/runtime/kotlin.yaml, Browsed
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

    /// docs/spec/runtime/kotlin.yaml, Browsed
    fun permitted(context: Context): Boolean =
      Build.VERSION.SDK_INT < 37 ||
        context.checkSelfPermission(Manifest.permission.ACCESS_LOCAL_NETWORK) == PackageManager.PERMISSION_GRANTED

    /// docs/spec/runtime/kotlin.yaml, Browsed
    private fun usable(address: InetAddress): Boolean =
      !address.isAnyLocalAddress && !address.isMulticastAddress && !(address is Inet6Address && address.isLinkLocalAddress)

    /// docs/spec/runtime/kotlin.yaml, Browsed
    private inline fun ended(end: () -> Unit) {
      try {
        end()
      } catch (_: IllegalArgumentException) {
      }
    }
  }
}

/// docs/spec/runtime/kotlin.yaml, Browsed
internal interface Reports {
  /// docs/spec/runtime/kotlin.yaml, Browsed
  val executor: Executor

  /// docs/spec/runtime/kotlin.yaml, Browsed
  fun post(work: () -> Unit)

  /// docs/spec/runtime/kotlin.yaml, Browsed; docs/spec/runtime/calls.yaml, Book
  fun found(key: ByteArray, addresses: ByteArray)

  /// docs/spec/runtime/kotlin.yaml, Browsed; docs/spec/runtime/calls.yaml, Book
  fun browsed()
}

/// docs/spec/sync/peers.yaml, Advertised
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

  /// docs/spec/sync/peers.yaml, Advertised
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

/// docs/spec/runtime/calls.yaml, Book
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
