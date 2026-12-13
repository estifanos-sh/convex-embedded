package dev.convex.embedded.notes

import android.app.Application
import android.content.Context
import android.content.Intent
import android.os.Bundle
import androidx.activity.ComponentActivity
import androidx.activity.compose.setContent
import androidx.activity.enableEdgeToEdge
import androidx.activity.viewModels
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.ViewModel
import androidx.lifecycle.ViewModelProvider
import androidx.lifecycle.lifecycleScope
import androidx.lifecycle.repeatOnLifecycle
import androidx.lifecycle.viewModelScope
import androidx.lifecycle.viewmodel.initializer
import androidx.lifecycle.viewmodel.viewModelFactory
import dev.convex.android.ConvexClientWithAuth
import dev.convex.android.Session
import dev.convex.android.SessionState
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CoroutineStart
import kotlinx.coroutines.Job
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.SharingStarted
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.combine
import kotlinx.coroutines.flow.flatMapLatest
import kotlinx.coroutines.flow.flowOf
import kotlinx.coroutines.flow.stateIn
import kotlinx.coroutines.launch

class NotesActivity : ComponentActivity() {
    private val viewModel: NotesViewModel by viewModels {
        val app = application
        val services = if (app is NotesApplication) app.services else AppServices(applicationContext)
        NotesViewModel.factory(services)
    }

    override fun onCreate(savedInstanceState: Bundle?) {
        enableEdgeToEdge()
        super.onCreate(savedInstanceState)
        setContent { NotesScreen(viewModel) }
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

/** The username field's passkey request: none yet, or open on these options among the field's suggestions. */
sealed interface Offer {
    data object Idle : Offer

    data class Open(val options: String) : Offer
}

sealed interface AuthPhase {
    data class Remembered(val pendingInvite: String? = null) : AuthPhase

    data class SignedOut(
        val draftName: String = "",
        val pendingInvite: String? = null,
        val offer: Offer = Offer.Idle,
    ) : AuthPhase

    /**
     * The form after a chosen passkey the deployment has no account for: it asks for a new
     * account's name, with no passkey request among the field's suggestions to offer that passkey again.
     */
    data class Unregistered(val draftName: String = "", val pendingInvite: String? = null) : AuthPhase

    /** A sign-in asked for: the button's, or a passkey chosen in the field's suggestions. */
    data class SigningIn(val asked: Asked, val pendingInvite: String? = null) : AuthPhase

    data class SignInFailed(
        val draftName: String,
        val failure: Failure,
        val pendingInvite: String? = null,
        val offer: Offer = Offer.Idle,
    ) : AuthPhase

    data class SignedIn(val workspace: Workspace) : AuthPhase

    data class SigningOut(val done: Job, val pendingInvite: String? = null) : AuthPhase

    val pendingInviteOrNull: String?
        get() = when (this) {
            is Remembered -> pendingInvite
            is SignedOut -> pendingInvite
            is Unregistered -> pendingInvite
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

    val connection = Connection(
        scope = viewModelScope,
        client = client,
        sessionFlow = _session,
        onOnline = { workspace?.reopen() },
    )

    private val _auth = MutableStateFlow<AuthPhase>(
        if (services.signIn.remembered) AuthPhase.Remembered() else AuthPhase.SignedOut(),
    )
    val auth: StateFlow<AuthPhase> = _auth.asStateFlow()

    private val _themeOverride = MutableStateFlow<Boolean?>(null)
    val themeOverride: StateFlow<Boolean?> = _themeOverride.asStateFlow()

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
        .stateIn(viewModelScope, SharingStarted.WhileSubscribed(5_000), false)

    init {
        viewModelScope.launch {
            try {
                Session.open(client).stateFlow.collect { _session.value = it }
            } catch (error: CancellationException) {
                throw error
            } catch (_: Exception) {
            }
        }
        val initial = _auth.value
        if (initial is AuthPhase.Remembered) {
            viewModelScope.launch {
                finishSignIn(initial, "", client.loginFromCache())
            }
        }
    }

    fun updateSignInName(next: String) {
        when (val now = _auth.value) {
            is AuthPhase.SignedOut -> _auth.value = now.copy(draftName = next)
            is AuthPhase.SignInFailed ->
                _auth.value = AuthPhase.SignedOut(draftName = next, pendingInvite = now.pendingInvite, offer = now.offer)
            is AuthPhase.Unregistered -> _auth.value = now.copy(draftName = next)
            else -> Unit
        }
    }

    /**
     * Opens the username field's passkey request while the form shows with none: the deployment's
     * challenge bound to no user. A sign-in asked meanwhile leaves the form, and the request with it.
     */
    fun offer() {
        val now = _auth.value
        if (now !is AuthPhase.SignedOut && now !is AuthPhase.SignInFailed) return
        viewModelScope.launch {
            val options = try {
                services.signIn.autofill()
            } catch (error: CancellationException) {
                throw error
            } catch (_: Exception) {
                return@launch
            }
            when (val shown = _auth.value) {
                is AuthPhase.SignedOut -> if (shown.offer == Offer.Idle) _auth.value = shown.copy(offer = Offer.Open(options))
                is AuthPhase.SignInFailed -> if (shown.offer == Offer.Idle) _auth.value = shown.copy(offer = Offer.Open(options))
                else -> Unit
            }
        }
    }

    /** Signs in with the passkey chosen among the username field's suggestions: its assertion, no name typed. */
    fun picked(response: String, activity: Context) {
        val (draft, offer) = when (val now = _auth.value) {
            is AuthPhase.SignedOut -> now.draftName to now.offer
            is AuthPhase.SignInFailed -> now.draftName to now.offer
            else -> return
        }
        if (offer !is Offer.Open) return
        viewModelScope.launch { ask(Asked.Picked(response, offer.options, draft), activity) }
    }

    fun submitSignIn(activity: Context) {
        val draft = when (val now = _auth.value) {
            is AuthPhase.SignedOut -> now.draftName.trim()
            is AuthPhase.SignInFailed -> now.draftName.trim()
            is AuthPhase.Unregistered -> now.draftName.trim()
            else -> return
        }
        if (draft.isEmpty()) return
        viewModelScope.launch { signIn(draft, activity) }
    }

    suspend fun signIn(name: String, activity: Context) = ask(Asked.Named(name), activity)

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
            is AuthPhase.Remembered, is AuthPhase.SignedOut, is AuthPhase.SignInFailed, is AuthPhase.Unregistered -> Unit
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
                    err is UnknownPasskey -> AuthPhase.Unregistered(pendingInvite = invite)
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
            is AuthPhase.Unregistered -> _auth.value = now.copy(pendingInvite = text)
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
            is AuthPhase.Remembered, is AuthPhase.SignedOut, is AuthPhase.SignInFailed, is AuthPhase.Unregistered,
            is AuthPhase.SigningIn,
            -> Unit
        }
    }

    fun setThemeOverride(dark: Boolean?) {
        _themeOverride.value = dark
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
