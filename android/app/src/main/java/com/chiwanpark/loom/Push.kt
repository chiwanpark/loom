package com.chiwanpark.loom

import android.Manifest
import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.app.RemoteInput
import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.content.pm.PackageManager
import android.graphics.drawable.Icon
import android.util.Log
import com.chiwanpark.loom.core.ApprovalDecision
import com.chiwanpark.loom.core.Delivery
import com.chiwanpark.loom.core.LoomException
import com.chiwanpark.loom.core.PushKind
import com.chiwanpark.loom.core.PushNotice
import com.chiwanpark.loom.ui.LoomIcons
import com.google.firebase.FirebaseApp
import com.google.firebase.messaging.FirebaseMessaging
import com.google.firebase.messaging.FirebaseMessagingService
import com.google.firebase.messaging.RemoteMessage
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.TimeoutCancellationException
import kotlinx.coroutines.launch
import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.withTimeout

private const val TAG = "LoomPush"

/**
 * Notifications from agents, through Firebase Cloud Messaging: the app tells
 * each paired host its FCM token, and the host's agents send sealed notices
 * through their relay when a tool call waits for approval or a turn ends.
 * Builds without a Firebase project (see build.gradle.kts) have none.
 */
class Push(private val app: LoomApplication) {
    /** Whether this build has a Firebase project to receive notifications with. */
    val available: Boolean by lazy { FirebaseApp.getApps(app).isNotEmpty() }

    private var token: String? = null

    /** The token each host (by name) was told, and hosts being told now. */
    private val told = mutableMapOf<String, String>()
    private val telling = mutableSetOf<String>()

    fun start() {
        createChannels()
        if (!available) return
        FirebaseMessaging.getInstance().token
            .addOnSuccessListener { token -> app.scope.launch { tokenChanged(token) } }
            .addOnFailureListener { e -> Log.w(TAG, "no FCM token", e) }
    }

    /** FCM gave the app a token, maybe a new one: the hosts hear of it again. */
    fun tokenChanged(newToken: String) {
        if (newToken == token) return
        token = newToken
        told.clear()
        app.oracles.all.forEach(::oracleLinked)
    }

    /**
     * A link to an oracle is up: tells it where to send this device's
     * notifications, unless it knows. The oracle gives the token to the
     * agents of its codespaces.
     */
    fun oracleLinked(link: OracleLink) {
        val current = token ?: return
        if (link.state != LinkState.Connected) return
        val host = link.host
        if (told[host] == current || !telling.add(host)) return
        app.scope.launch {
            try {
                link.connection().setPushToken(current)
                told[host] = current
            } catch (e: LoomException) {
                Log.w(TAG, "could not register for notifications with $host: ${e.userMessage()}")
            } finally {
                telling.remove(host)
            }
        }
    }

    /** Tells the hosts again, as after pairing, which makes a host forget the token. */
    fun tellAgain() {
        told.clear()
        app.oracles.all.forEach(::oracleLinked)
    }

    private fun createChannels() {
        val manager = app.getSystemService(NotificationManager::class.java) ?: return
        manager.createNotificationChannels(
            listOf(
                NotificationChannel(CHANNEL_APPROVALS, "Approvals", NotificationManager.IMPORTANCE_HIGH)
                    .apply { description = "A tool call waits for your approval." },
                NotificationChannel(CHANNEL_FINISHED, "Finished turns", NotificationManager.IMPORTANCE_DEFAULT)
                    .apply { description = "An agent finished answering." },
                NotificationChannel(CHANNEL_FAILED, "Failed turns", NotificationManager.IMPORTANCE_HIGH)
                    .apply { description = "An agent's turn failed." },
            ),
        )
    }

    /** Shows a notice, unless its session is on screen; a seen notice takes the session's notification down. */
    fun show(notice: PushNotice) {
        if (notice.kind == PushKind.SEEN) {
            takeDown(notice.host, notice.session, notice.at.toLong() * 1000)
            return
        }
        if (onScreen(notice.host, notice.session)) return
        if (app.checkSelfPermission(Manifest.permission.POST_NOTIFICATIONS) != PackageManager.PERMISSION_GRANTED) return
        val manager = app.getSystemService(NotificationManager::class.java) ?: return
        val title = notice.title?.takeIf { it.isNotBlank() } ?: "Session"
        val (channel, text) = when (notice.kind) {
            PushKind.APPROVAL -> CHANNEL_APPROVALS to "Waiting for approval" + (notice.detail?.let { ": $it" } ?: "")
            PushKind.FINISHED -> CHANNEL_FINISHED to (notice.detail ?: "Finished.")
            PushKind.FAILED -> CHANNEL_FAILED to "Failed" + (notice.detail?.let { ": $it" } ?: "")
            PushKind.SEEN -> return
        }
        val workspace = if (notice.codespace != null) notice.workspace else notice.workspace.trimEnd('/').substringAfterLast('/')
        val target = Target(notice.host, notice.instance, notice.workspace, notice.session, title)
        val actions = when (notice.kind) {
            PushKind.APPROVAL -> notice.callId?.let { call ->
                listOf(
                    decideAction(target, call, ApprovalDecision.ALLOW, "Allow", LoomIcons.Check),
                    decideAction(target, call, ApprovalDecision.DENY, "Deny", LoomIcons.X),
                )
            }.orEmpty()
            PushKind.FINISHED, PushKind.FAILED -> listOf(replyAction(target))
            PushKind.SEEN -> emptyList()
        }
        val notification = Notification.Builder(app, channel)
            .setSmallIcon(R.drawable.ic_launcher_monochrome)
            .setContentTitle(title)
            .setContentText(text)
            .setStyle(Notification.BigTextStyle().bigText(text))
            .setSubText(subText(workspace, notice.host))
            .setWhen(notice.at.toLong() * 1000)
            .setShowWhen(true)
            .setCategory(
                if (notice.kind == PushKind.APPROVAL) {
                    Notification.CATEGORY_REMINDER
                } else {
                    Notification.CATEGORY_STATUS
                },
            )
            .setContentIntent(openIntent(target))
            .setActions(*actions.toTypedArray())
            .setAutoCancel(true)
            .build()
        // One notification a session: a later notice replaces the earlier one.
        manager.notify(tag(notice.host, notice.session), NOTIFICATION_ID, notification)
    }

    private data class Target(
        val host: String,
        val instance: String,
        val workspace: String,
        val session: String,
        val title: String,
    ) {
        fun putInto(intent: Intent) = intent.apply {
            putExtra(EXTRA_HOST, host)
            putExtra(EXTRA_INSTANCE, instance)
            putExtra(EXTRA_WORKSPACE, workspace)
            putExtra(EXTRA_SESSION, session)
            putExtra(EXTRA_TITLE, title)
        }

        companion object {
            fun of(intent: Intent): Target? = Target(
                intent.getStringExtra(EXTRA_HOST) ?: return null,
                intent.getStringExtra(EXTRA_INSTANCE) ?: return null,
                intent.getStringExtra(EXTRA_WORKSPACE).orEmpty(),
                intent.getStringExtra(EXTRA_SESSION) ?: return null,
                intent.getStringExtra(EXTRA_TITLE) ?: "Session",
            )
        }
    }

    private fun subText(workspace: String, host: String) =
        if (app.directory.hosts.size > 1) "$workspace · $host" else workspace

    private fun openIntent(target: Target): PendingIntent {
        val open = target.putInto(Intent(app, MainActivity::class.java)).apply {
            action = ACTION_OPEN_SESSION
            flags = Intent.FLAG_ACTIVITY_NEW_TASK or Intent.FLAG_ACTIVITY_CLEAR_TOP
        }
        return PendingIntent.getActivity(
            app,
            tag(target.host, target.session).hashCode(),
            open,
            PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_IMMUTABLE,
        )
    }

    private fun decideAction(target: Target, call: String, decision: ApprovalDecision, label: String, icon: Int): Notification.Action {
        val intent = target.putInto(Intent(app, NotificationActionReceiver::class.java)).apply {
            action = ACTION_DECIDE
            putExtra(EXTRA_CALL, call)
            putExtra(EXTRA_DECISION, decision.name)
        }
        val pending = PendingIntent.getBroadcast(
            app,
            "${tag(target.host, target.session)}/${decision.name}".hashCode(),
            intent,
            PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_IMMUTABLE,
        )
        return Notification.Action.Builder(Icon.createWithResource(app, icon), label, pending)
            .setAuthenticationRequired(true)
            .build()
    }

    private fun replyAction(target: Target): Notification.Action {
        val intent = target.putInto(Intent(app, NotificationActionReceiver::class.java)).apply { action = ACTION_REPLY }
        val pending = PendingIntent.getBroadcast(
            app,
            "${tag(target.host, target.session)}/reply".hashCode(),
            intent,
            PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_MUTABLE,
        )
        val input = RemoteInput.Builder(EXTRA_REPLY).setLabel("Message").build()
        return Notification.Action.Builder(Icon.createWithResource(app, LoomIcons.CornerDownRight), "Reply", pending)
            .addRemoteInput(input)
            .setAllowGeneratedReplies(false)
            .setAuthenticationRequired(true)
            .build()
    }

    suspend fun act(intent: Intent) {
        val target = Target.of(intent) ?: return
        val loom = app.core.getOrNull() ?: return
        val reply = RemoteInput.getResultsFromIntent(intent)?.getCharSequence(EXTRA_REPLY)?.toString()
        val what = when (intent.action) {
            ACTION_DECIDE -> if (intent.getStringExtra(EXTRA_DECISION) == ApprovalDecision.DENY.name) "deny" else "allow"
            else -> "send the reply"
        }
        if (app.directory.hosts.isEmpty()) app.directory.refresh(loom)
        app.links.expect(loom, target.host, target.instance, target.workspace)
        val link = app.links.get(loom, target.host, target.instance)
        try {
            withTimeout(ACTION_TIMEOUT_MS) {
                val connection = link.awaitConnection(ACTION_TIMEOUT_MS)
                when (intent.action) {
                    ACTION_DECIDE -> {
                        val call = intent.getStringExtra(EXTRA_CALL) ?: return@withTimeout
                        val decision = ApprovalDecision.valueOf(intent.getStringExtra(EXTRA_DECISION) ?: return@withTimeout)
                        connection.resolveApproval(target.session, call, decision)
                    }
                    ACTION_REPLY -> {
                        if (reply.isNullOrBlank()) return@withTimeout
                        connection.sendPrompt(target.session, reply, emptyList(), Delivery.QUEUE)
                    }
                }
            }
            clear(target.host, target.session)
        } catch (e: TimeoutCancellationException) {
            failed(target, "Could not $what: the agent did not answer in time.")
        } catch (e: LoomException) {
            failed(target, "Could not $what: ${e.userMessage()}")
        }
    }

    private fun failed(target: Target, message: String) {
        val manager = app.getSystemService(NotificationManager::class.java) ?: return
        val notification = Notification.Builder(app, CHANNEL_APPROVALS)
            .setSmallIcon(R.drawable.ic_launcher_monochrome)
            .setContentTitle(target.title)
            .setContentText(message)
            .setStyle(Notification.BigTextStyle().bigText("$message Tap to open the session."))
            .setSubText(subText(target.workspace, target.host))
            .setContentIntent(openIntent(target))
            .setOnlyAlertOnce(true)
            .setAutoCancel(true)
            .build()
        manager.notify(tag(target.host, target.session), NOTIFICATION_ID, notification)
    }

    /** Takes down a session's notification, as when it is opened. */
    fun clear(host: String, session: String) {
        app.getSystemService(NotificationManager::class.java)?.cancel(tag(host, session), NOTIFICATION_ID)
    }

    private fun takeDown(host: String, session: String, until: Long) {
        val manager = app.getSystemService(NotificationManager::class.java) ?: return
        val tag = tag(host, session)
        val shown = manager.activeNotifications.firstOrNull { it.tag == tag && it.id == NOTIFICATION_ID } ?: return
        if (shown.notification.`when` <= until) manager.cancel(tag, NOTIFICATION_ID)
    }

    private fun onScreen(host: String, session: String): Boolean {
        if (!app.foreground.value) return false
        val screen = app.navigator.stack.lastOrNull() as? Screen.Codespace ?: return false
        return screen.shows(host, session)
    }

    private fun tag(host: String, session: String) = "$host/$session"

    companion object {
        const val ACTION_OPEN_SESSION = "com.chiwanpark.loom.OPEN_SESSION"
        const val ACTION_DECIDE = "com.chiwanpark.loom.DECIDE"
        const val ACTION_REPLY = "com.chiwanpark.loom.REPLY"
        const val EXTRA_HOST = "host"
        const val EXTRA_INSTANCE = "instance"
        const val EXTRA_WORKSPACE = "workspace"
        const val EXTRA_SESSION = "session"
        private const val EXTRA_TITLE = "title"
        private const val EXTRA_CALL = "call"
        private const val EXTRA_DECISION = "decision"
        private const val EXTRA_REPLY = "reply"
        private const val CHANNEL_APPROVALS = "approvals"
        private const val CHANNEL_FINISHED = "finished"
        private const val CHANNEL_FAILED = "failed"
        private const val NOTIFICATION_ID = 1
        private const val ACTION_TIMEOUT_MS = 20_000L
    }
}

class NotificationActionReceiver : BroadcastReceiver() {
    override fun onReceive(context: Context, intent: Intent) {
        val app = context.applicationContext as LoomApplication
        val pending = goAsync()
        app.scope.launch {
            try {
                app.push.act(intent)
            } finally {
                pending.finish()
            }
        }
    }
}

/** Receives FCM's messages and tokens. */
class LoomMessagingService : FirebaseMessagingService() {
    private val app get() = application as LoomApplication

    override fun onNewToken(token: String) {
        app.scope.launch { app.push.tokenChanged(token) }
    }

    /** A sealed notice from an agent: `h` is its host's ID, `p` the notice. */
    override fun onMessageReceived(message: RemoteMessage) {
        val host = message.data["h"] ?: return
        val payload = message.data["p"] ?: return
        val loom = app.core.getOrNull() ?: return
        val notice = try {
            loom.openPush(host, payload)
        } catch (e: LoomException) {
            Log.w(TAG, "dropped a notification: ${e.userMessage()}")
            return
        }
        // The screens live on the main thread; the notification is up before
        // this returns and the system may end the process.
        runBlocking(Dispatchers.Main) { app.push.show(notice) }
    }
}
