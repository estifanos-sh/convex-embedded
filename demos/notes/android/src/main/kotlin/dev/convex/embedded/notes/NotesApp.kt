package dev.convex.embedded.notes

import android.content.Context
import android.content.Intent
import android.os.Bundle
import androidx.activity.ComponentActivity
import androidx.activity.compose.setContent
import androidx.activity.enableEdgeToEdge
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.runtime.snapshotFlow
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.lifecycleScope
import androidx.lifecycle.repeatOnLifecycle
import dev.convex.android.ConvexClientWithAuth
import dev.convex.android.Session
import dev.convex.android.SessionState
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.MainScope
import kotlinx.coroutines.launch
import kotlinx.coroutines.plus

class NotesActivity : ComponentActivity() {
    override fun onCreate(savedInstanceState: Bundle?) {
        enableEdgeToEdge()
        super.onCreate(savedInstanceState)
        setContent { NotesScreen(app) }
        drill(intent)
        // Reader mode turns this phone's own card emulation off, so it is on only on a phone
        // holding the keys, and never on one waiting to be added.
        val reader = Reader(this) { request -> app.workspace?.approving = request }
        lifecycleScope.launch {
            repeatOnLifecycle(Lifecycle.State.RESUMED) {
                try {
                    snapshotFlow { app.workspace?.let { !it.locked && it.keys.value != null } == true }.collect { holds ->
                        if (holds) reader.open() else reader.close()
                    }
                } finally {
                    reader.close()
                }
            }
        }
    }

    override fun onNewIntent(intent: Intent) {
        super.onNewIntent(intent)
        drill(intent)
    }

    private val app: AppModel
        get() = (application as NotesApplication).app

    private fun drill(intent: Intent) {
        intent.getStringExtra("drill")?.let { steps -> lifecycleScope.launch { Drill.run(app, steps) } }
    }
}

/** The process's one client and model: an activity recreated on rotation finds them as they were. */
class NotesApplication : android.app.Application() {
    val app by lazy { AppModel(this) }
}

/**
 * The app's one composition root: the client signed in by name, the replication link, the peer
 * session with this user's other devices, and the signed-in [Workspace].
 */
class AppModel(private val context: Context) {
    val scope: CoroutineScope = MainScope() + Dispatchers.Main.immediate
    private val signIn = SignIn(context.getSharedPreferences("notes", Context.MODE_PRIVATE))
    val client = ConvexClientWithAuth(BuildConfig.DEPLOYMENT_URL, signIn)
    val connection = Connection(scope, client, deployed = BuildConfig.DEPLOYMENT_URL.isNotEmpty())
    val perf = Perf()

    /** The signed-in user's workspace; null while signed out. */
    var workspace by mutableStateOf<Workspace?>(null)
        private set
    var signing by mutableStateOf(false)
        private set

    /** Whether the name this device signed in with last is being signed in again. */
    var restoring by mutableStateOf(signIn.name != null)
        private set
    var signFailure by mutableStateOf<String?>(null)

    /**
     * The peer session with this user's other devices, always open: it dials nothing while no
     * member is reachable (`docs/spec/sync/peers.yaml`, Dialed).
     */
    var session by mutableStateOf<SessionState>(SessionState.Closed)
        private set

    /** The theme a drill pins for a screenshot; null follows the system. */
    var dark by mutableStateOf<Boolean?>(null)

    init {
        connection.opened = { workspace?.reopen() }
        scope.launch {
            try {
                Session.open(client).stateFlow.collect { session = it }
            } catch (error: CancellationException) {
                throw error
            } catch (_: Exception) {
            }
        }
        if (signIn.name != null) scope.launch { start(client.loginFromCache()) }
    }

    /** Signs in as [name]: the device signs its own token, so this works offline. */
    suspend fun signIn(name: String) {
        if (signing) return
        signing = true
        signFailure = null
        signIn.name = name
        start(client.login(context))
        signing = false
    }

    private fun start(result: Result<String>) {
        restoring = false
        result.onSuccess { name ->
            workspace?.close()
            workspace = Workspace(this, name)
        }.onFailure { signFailure = explain(it) }
    }

    suspend fun signOut() {
        workspace?.close()
        workspace = null
        client.logout(context)
    }
}
