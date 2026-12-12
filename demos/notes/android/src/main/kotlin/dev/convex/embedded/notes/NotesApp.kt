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
import kotlinx.coroutines.CoroutineStart
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.MainScope
import kotlinx.coroutines.launch
import kotlinx.coroutines.plus

class NotesActivity : ComponentActivity() {
    override fun onCreate(savedInstanceState: Bundle?) {
        enableEdgeToEdge()
        super.onCreate(savedInstanceState)
        setContent { NotesScreen(app) }
        if (savedInstanceState == null) drill(intent)
        link(intent)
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
        link(intent)
    }

    private val app: AppModel
        get() = (application as NotesApplication).app

    private fun drill(intent: Intent) {
        intent.getStringExtra("drill")?.let { steps -> app.scope.launch { Drill.run(app, this@NotesActivity, steps) } }
    }

    /**
     * An invite link the system opened here, `<origin>/join#<text>`: its fragment, as the link
     * carries it, is what `keys.unlock` reads (the web's `location.hash`).
     */
    private fun link(intent: Intent) {
        if (intent.action != Intent.ACTION_VIEW) return
        val path = intent.data?.path?.trimEnd('/') ?: return
        if (path == "/join") app.join(intent.data?.encodedFragment.orEmpty())
    }
}

/** The process's one client and model: an activity recreated on rotation finds them as they were. */
class NotesApplication : android.app.Application() {
    val app by lazy { AppModel(this) }
}

/**
 * The app's one composition root: the client signed in with a passkey, the replication link, the peer
 * session with this user's other devices, and the signed-in [Workspace].
 */
class AppModel(private val context: Context) {
    val scope: CoroutineScope = MainScope() + Dispatchers.Main.immediate
    private val signIn = SignIn(context.getSharedPreferences("notes", Context.MODE_PRIVATE), BuildConfig.DEPLOYMENT_URL)
    private val telemetry = BuildConfig.SITE_URL.takeIf { it.isNotEmpty() }?.let { Telemetry(it, BuildConfig.DEPLOYMENT_URL, context) }
    val client = ConvexClientWithAuth(BuildConfig.DEPLOYMENT_URL, signIn, exporter = telemetry)
    val connection = Connection(scope, client, deployed = BuildConfig.DEPLOYMENT_URL.isNotEmpty())
    val perf = Perf()

    /**
     * Where sign-in stands. [Restore] and [Entry] wait on a sign-in and end on its answer, only
     * while still the current state; [Exit] waits on a sign-out, which a sign-in awaits before it
     * starts, so it never signs out the user who signed in meanwhile.
     */
    sealed interface Auth {
        /** Signing in again with the session this device holds. */
        data object Restore : Auth

        data object SignedOut : Auth

        data class Failed(val failure: Failure) : Auth {
            val message: String
                get() = failure.message
        }

        /** Signing in or up as a username just given, with a passkey. */
        class Entry : Auth

        data class SignedIn(val workspace: Workspace) : Auth

        /** Signing out: [done] ends once the client is logged out. */
        data class Exit(val done: Job) : Auth
    }

    var auth by mutableStateOf<Auth>(if (signIn.remembered) Auth.Restore else Auth.SignedOut)
        private set

    /** The signed-in user's workspace; null while not signed in. */
    val workspace: Workspace?
        get() = (auth as? Auth.SignedIn)?.workspace

    /**
     * The peer session with this user's other devices, always open: it dials nothing while no
     * member is reachable (`docs/spec/sync/peers.yaml`, Dialed).
     */
    var session by mutableStateOf<SessionState>(SessionState.Closed)
        private set

    /** An invite link opened while signed out, which the workspace opens once signed in. */
    private var invited: String? = null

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
        if (auth == Auth.Restore) scope.launch { start(Auth.Restore, client.loginFromCache()) }
    }

    /** Signs in or up as [name] with a passkey, its sheet shown over [activity]. */
    suspend fun signIn(name: String, activity: Context) {
        var now = auth
        while (now is Auth.Exit) {
            now.done.join()
            now = auth
        }
        when (now) {
            is Auth.Entry, is Auth.Exit -> return
            is Auth.SignedIn -> now.workspace.close()
            Auth.Restore, Auth.SignedOut, is Auth.Failed -> Unit
        }
        val entry = Auth.Entry()
        auth = entry
        signIn.name = name
        val result = try {
            client.login(activity)
        } catch (error: CancellationException) {
            if (auth === entry) auth = Auth.SignedOut
            throw error
        }
        start(entry, result)
    }

    private fun start(asked: Auth, result: Result<Account>) {
        if (auth !== asked) return
        auth = result.fold(
            { account ->
                Auth.SignedIn(
                    Workspace(this, account.user, account.name).also { opened ->
                        invited?.let { opened.go(Route.Join(it)) }
                        invited = null
                    },
                )
            },
            {
                if (asked == Auth.Restore) Auth.SignedOut
                else Auth.Failed((it as? SignInRefused)?.let { refused -> Failure.Said(refused.message ?: "") } ?: explain(it))
            },
        )
    }

    /** Opens the invite link whose text is [text]: now, or once someone signs in. */
    fun join(text: String) {
        val opened = workspace
        if (opened == null) invited = text else opened.go(Route.Join(text))
    }

    /** Signs out: the workspace closes, then the client logs out. A second call awaits the first. */
    suspend fun signOut() {
        when (val now = auth) {
            is Auth.Exit -> now.done.join()
            is Auth.SignedIn -> {
                val done = scope.launch(start = CoroutineStart.LAZY) {
                    try {
                        client.logout(context)
                    } finally {
                        auth = Auth.SignedOut
                    }
                }
                auth = Auth.Exit(done)
                now.workspace.close()
                done.join()
            }
            Auth.Restore, Auth.SignedOut, is Auth.Failed, is Auth.Entry -> Unit
        }
    }
}
