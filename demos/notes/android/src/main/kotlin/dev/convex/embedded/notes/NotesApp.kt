package dev.convex.embedded.notes

import android.Manifest
import android.app.Application
import android.content.Context
import android.content.Intent
import android.content.pm.PackageManager
import android.os.Build
import android.util.Log
import android.os.Bundle
import androidx.activity.ComponentActivity
import androidx.activity.compose.setContent
import androidx.activity.enableEdgeToEdge
import androidx.activity.result.contract.ActivityResultContracts
import androidx.activity.viewModels
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.ViewModel
import androidx.lifecycle.ViewModelProvider
import androidx.lifecycle.lifecycleScope
import androidx.lifecycle.repeatOnLifecycle
import androidx.lifecycle.viewModelScope
import androidx.lifecycle.viewmodel.initializer
import androidx.lifecycle.viewmodel.viewModelFactory
import sh.estifanos.convex.embedded.ConvexClientWithAuth
import sh.estifanos.convex.embedded.Session
import sh.estifanos.convex.embedded.SessionState
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CoroutineStart
import kotlinx.coroutines.Job
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.SharingStarted
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.collectLatest
import kotlinx.coroutines.flow.combine
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.flow.flatMapLatest
import kotlinx.coroutines.flow.flowOf
import kotlinx.coroutines.flow.stateIn
import kotlinx.coroutines.launch

/**
 * The local network permission the peer session's discovery needs from API 37: the session opens
 * once the user has answered, granted or not, since its endpoint advertises only as it opens.
 */
enum class LocalNetwork { Unasked, Asked, Answered }

/** The app's colours: the system's, or the one the bench drill sets (`theme:dark`, `theme:light`). */
enum class Appearance { System, Light, Dark }

class NotesActivity : ComponentActivity() {
    private val viewModel: NotesViewModel by viewModels {
        // The manifest names NotesApplication, whose services are the app's one client.
        NotesViewModel.factory(checkNotNull(application as? NotesApplication).services)
    }

    private val localNetwork = registerForActivityResult(ActivityResultContracts.RequestPermission()) {
        viewModel.answerLocalNetwork()
    }

    override fun onCreate(savedInstanceState: Bundle?) {
        enableEdgeToEdge()
        super.onCreate(savedInstanceState)
        setContent { NotesScreen(viewModel) }
        if (viewModel.localNetwork.value == LocalNetwork.Unasked) {
            if (Build.VERSION.SDK_INT >= 37 &&
                checkSelfPermission(Manifest.permission.ACCESS_LOCAL_NETWORK) != PackageManager.PERMISSION_GRANTED
            ) {
                viewModel.askLocalNetwork()
                localNetwork.launch(Manifest.permission.ACCESS_LOCAL_NETWORK)
            } else {
                viewModel.answerLocalNetwork()
            }
        }
        if (savedInstanceState == null) drill(intent)
        link(intent)
        val reader = Reader(this) { request -> viewModel.workspace?.requestApproval(request) }
        lifecycleScope.launch {
            repeatOnLifecycle(Lifecycle.State.RESUMED) {
                try {
                    viewModel.canReadNfc.collect { holds ->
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

    private fun drill(intent: Intent) {
        intent.getStringExtra("drill")?.let { steps ->
            viewModel.runDrill(this, steps)
        }
    }

    private fun link(intent: Intent) {
        if (intent.action != Intent.ACTION_VIEW) return
        val path = intent.data?.path?.trimEnd('/') ?: return
        if (path == "/join") viewModel.join(intent.data?.encodedFragment.orEmpty())
    }
}

class NotesApplication : Application() {
    val services by lazy { AppServices(this) }
}

class AppServices(val appContext: Context) {
    val signIn = SignIn(
        appContext.getSharedPreferences("notes", Context.MODE_PRIVATE),
        BuildConfig.DEPLOYMENT_URL,
    )
    private val telemetry = BuildConfig.SITE_URL
        .takeIf { it.isNotEmpty() }
        ?.let { Telemetry(it, BuildConfig.DEPLOYMENT_URL, appContext) }
    val client = ConvexClientWithAuth(BuildConfig.DEPLOYMENT_URL, signIn, exporter = telemetry)
    val nfcRequest = MutableStateFlow<String?>(null)
}

sealed interface AuthPhase {
    data class Remembered(val pendingInvite: String? = null) : AuthPhase

    data class SignedOut(val draftName: String = "", val pendingInvite: String? = null) : AuthPhase

    /** A sign-in asked for: a passkey's, or a new account's. */
    data class SigningIn(val asked: Asked, val pendingInvite: String? = null) : AuthPhase

    data class SignInFailed(
        val draftName: String,
        val failure: Failure,
        val pendingInvite: String? = null,
    ) : AuthPhase

    data class SignedIn(val workspace: Workspace) : AuthPhase

    data class SigningOut(val done: Job, val pendingInvite: String? = null) : AuthPhase

    val pendingInviteOrNull: String?
        get() = when (this) {
            is Remembered -> pendingInvite
            is SignedOut -> pendingInvite
            is SigningIn -> pendingInvite
            is SignInFailed -> pendingInvite
            is SigningOut -> pendingInvite
            is SignedIn -> null
        }
}

@OptIn(kotlinx.coroutines.ExperimentalCoroutinesApi::class)
class NotesViewModel(val services: AppServices) : ViewModel() {
    val client = services.client

    private val _session = MutableStateFlow<SessionState>(SessionState.Closed)
    val session: StateFlow<SessionState> = _session.asStateFlow()

    private val _localNetwork = MutableStateFlow(LocalNetwork.Unasked)
    val localNetwork: StateFlow<LocalNetwork> = _localNetwork.asStateFlow()

    val connection = Connection(
        scope = viewModelScope,
        client = client,
        sessionFlow = _session,
    )

    private val _auth = MutableStateFlow<AuthPhase>(
        if (services.signIn.remembered) AuthPhase.Remembered() else AuthPhase.SignedOut(),
    )
    val auth: StateFlow<AuthPhase> = _auth.asStateFlow()

    private val _appearance = MutableStateFlow(Appearance.System)
    val appearance: StateFlow<Appearance> = _appearance.asStateFlow()

    val workspace: Workspace?
        get() = when (val now = _auth.value) {
            is AuthPhase.SignedIn -> now.workspace
            else -> null
        }

    val canReadNfc: StateFlow<Boolean> = _auth
        .flatMapLatest { phase ->
            when (phase) {
                is AuthPhase.SignedIn -> phase.workspace.keys.state.combine(phase.workspace.route) { keys, route ->
                    val unlocked = keys.valueOrNull?.let { !it.locked } == true
                    unlocked && route != Route.Locked
                }
                else -> flowOf(false)
            }
        }
        .stateIn(viewModelScope, SharingStarted.Eagerly, false)

    init {
        viewModelScope.launch {
            _auth.collectLatest { phase ->
                if (phase is AuthPhase.SignedIn) connection.onlines.collect { phase.workspace.reopen() }
            }
        }
        viewModelScope.launch {
            _localNetwork.first { it == LocalNetwork.Answered }
            try {
                Session.open(client).stateFlow.collect { _session.value = it }
            } catch (error: CancellationException) {
                throw error
            } catch (error: Exception) {
                Log.w("Notes", "The peer session did not open; sharing stays off: ${explain(error).told}")
            }
        }
        val initial = _auth.value
        if (initial is AuthPhase.Remembered) {
            viewModelScope.launch {
                finishSignIn(initial, "", client.loginFromCache())
            }
        }
    }

    fun askLocalNetwork() {
        _localNetwork.value = LocalNetwork.Asked
    }

    fun answerLocalNetwork() {
        _localNetwork.value = LocalNetwork.Answered
    }

    fun updateSignInName(next: String) {
        when (val now = _auth.value) {
            is AuthPhase.SignedOut -> _auth.value = now.copy(draftName = next)
            is AuthPhase.SignInFailed ->
                _auth.value = AuthPhase.SignedOut(draftName = next, pendingInvite = now.pendingInvite)
            else -> Unit
        }
    }

    /** Sign in with passkey: the system's sheet offers every passkey for `RP_ID`, the one chosen naming the account. */
    fun signInWithPasskey(activity: Context) {
        val draft = when (val now = _auth.value) {
            is AuthPhase.SignedOut -> now.draftName
            is AuthPhase.SignInFailed -> now.draftName
            else -> return
        }
        viewModelScope.launch { ask(Asked.Passkey(draft), activity) }
    }

    fun submitCreate(activity: Context) {
        val draft = when (val now = _auth.value) {
            is AuthPhase.SignedOut -> now.draftName.trim()
            is AuthPhase.SignInFailed -> now.draftName.trim()
            else -> return
        }
        if (draft.isEmpty()) return
        viewModelScope.launch { create(draft, activity) }
    }

    /** Create account: a new passkey for this name, refused if the name is taken. */
    suspend fun create(name: String, activity: Context) = ask(Asked.Create(name), activity)

    private suspend fun ask(asked: Asked, activity: Context) {
        var now = _auth.value
        while (now is AuthPhase.SigningOut) {
            now.done.join()
            now = _auth.value
        }
        val invite = now.pendingInviteOrNull
        when (now) {
            is AuthPhase.SigningIn, is AuthPhase.SigningOut -> return
            is AuthPhase.SignedIn -> now.workspace.close()
            is AuthPhase.Remembered, is AuthPhase.SignedOut, is AuthPhase.SignInFailed -> Unit
        }
        val entry = AuthPhase.SigningIn(asked, invite)
        _auth.value = entry
        services.signIn.asked = asked
        val result = try {
            client.login(activity)
        } catch (error: CancellationException) {
            if (_auth.value === entry) _auth.value = AuthPhase.SignedOut(draftName = asked.draft, pendingInvite = invite)
            throw error
        }
        finishSignIn(entry, asked.draft, result)
    }

    private fun finishSignIn(asked: AuthPhase, typedName: String, result: Result<Account>) {
        if (_auth.value !== asked) return
        val invite = asked.pendingInviteOrNull
        _auth.value = result.fold(
            { account ->
                val opened = Workspace(
                    services = services,
                    scope = viewModelScope,
                    sync = connection.state,
                    user = account.user,
                    name = account.name,
                    onSignOut = { viewModelScope.launch { signOut() } },
                )
                if (!invite.isNullOrEmpty()) opened.openJoin(invite)
                AuthPhase.SignedIn(opened)
            },
            { err ->
                when {
                    asked is AuthPhase.Remembered -> AuthPhase.SignedOut(pendingInvite = invite)
                    else -> {
                        val failure = when (err) {
                            is SignInRefused -> err.failure
                            else -> explain(err)
                        }
                        AuthPhase.SignInFailed(draftName = typedName, failure = failure, pendingInvite = invite)
                    }
                }
            },
        )
    }

    fun join(text: String) {
        when (val now = _auth.value) {
            is AuthPhase.SignedIn -> now.workspace.openJoin(text)
            is AuthPhase.Remembered -> _auth.value = now.copy(pendingInvite = text)
            is AuthPhase.SignedOut -> _auth.value = now.copy(pendingInvite = text)
            is AuthPhase.SigningIn -> _auth.value = now.copy(pendingInvite = text)
            is AuthPhase.SignInFailed -> _auth.value = now.copy(pendingInvite = text)
            is AuthPhase.SigningOut -> _auth.value = now.copy(pendingInvite = text)
        }
    }

    suspend fun signOut() {
        when (val now = _auth.value) {
            is AuthPhase.SigningOut -> now.done.join()
            is AuthPhase.SignedIn -> {
                val done = viewModelScope.launch(start = CoroutineStart.LAZY) {
                    try {
                        client.logout(services.appContext)
                    } finally {
                        val pending = _auth.value.pendingInviteOrNull
                        _auth.value = AuthPhase.SignedOut(pendingInvite = pending)
                    }
                }
                _auth.value = AuthPhase.SigningOut(done)
                now.workspace.close()
                done.join()
            }
            is AuthPhase.Remembered, is AuthPhase.SignedOut, is AuthPhase.SignInFailed,
            is AuthPhase.SigningIn,
            -> Unit
        }
    }

    fun setAppearance(appearance: Appearance) {
        _appearance.value = appearance
    }

    fun runDrill(activity: Context, steps: String) {
        viewModelScope.launch {
            Drill.run(this@NotesViewModel, activity, steps)
        }
    }

    companion object {
        fun factory(services: AppServices): ViewModelProvider.Factory =
            viewModelFactory {
                initializer { NotesViewModel(services) }
            }
    }
}
