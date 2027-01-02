package com.atlify.lytt

import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.app.Service
import android.content.Context
import android.content.Intent
import android.media.MediaScannerConnection
import android.net.ConnectivityManager
import android.net.Network
import android.net.wifi.WifiManager
import android.os.Environment
import android.os.IBinder
import android.os.StatFs
import android.util.Log
import androidx.core.app.NotificationCompat
import com.atlify.lytt.ffi.FfiPhoneCallback
import com.atlify.lytt.ffi.FfiStorageStats
import com.atlify.lytt.ffi.LyttNode
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.cancel
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.launch
import java.io.File

data class UiPairedPeer(
    val endpointId: String,
    val name: String,
    val lastSeenMs: Long,
)

data class UiSyncState(
    val enabled: Boolean = true,
    val running: Boolean = false,
    val directOnly: Boolean = false,
    val endpointId: String = "",
    val connectedCount: Int = 0,
    val directPeers: Int = 0,
    val pairingTicket: String? = null,
    val pairingExpiresAtMs: Long = 0L,
    val pairingSecondsLeft: Int = 0,
    val peers: List<UiPairedPeer> = emptyList(),
    val statusNotice: String? = null,
    val filesVersion: Long = 0L,
)

/**
 * Foreground service hosting Lytt's Rust Iroh 1.7 peer-to-peer sync engine (`liblytt_ffi.so`).
 * Accepts authenticated QUIC connections from paired Lytt Desktop peers, writes incoming audio
 * and `.m3u8` playlists directly to internal storage, and updates Android MediaStore.
 */
class LyttSyncService : Service() {

    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.IO)
    @Volatile
    private var node: LyttNode? = null
    private var networkCallback: ConnectivityManager.NetworkCallback? = null
    private var multicastLock: WifiManager.MulticastLock? = null

    override fun onBind(intent: Intent?): IBinder? = null

    override fun onCreate() {
        super.onCreate()
        activeService = this
        createChannel()
        startForeground(NOTIF_ID, buildNotification(0))
        acquireMulticastLock()
        startIrohNode()
        registerNetworkCallback()
        startStatusTicker()
    }

    override fun onStartCommand(intent: Intent?, flags: Int, startId: Int): Int {
        return START_STICKY
    }

    override fun onDestroy() {
        unregisterNetworkCallback()
        releaseMulticastLock()
        val n = node
        node = null
        PlaybackLink.disconnect()
        scope.cancel()
        if (n != null) {
            SharedAudio.detach(n)
            Thread({
                runCatching {
                    n.stopSync()
                    SharedAudio.retire(n)
                }
            }, "lytt-iroh-stop").start()
        }
        if (activeService === this) activeService = null
        _syncState.value = _syncState.value.copy(
            running = false,
            connectedCount = 0,
            directPeers = 0,
            pairingTicket = null,
            pairingExpiresAtMs = 0L,
            pairingSecondsLeft = 0,
        )
        super.onDestroy()
    }

    private fun acquireMulticastLock() {
        runCatching {
            val wm = applicationContext.getSystemService(Context.WIFI_SERVICE) as? WifiManager
            val lock = wm?.createMulticastLock("lytt-iroh-mdns")
            lock?.setReferenceCounted(false)
            lock?.acquire()
            multicastLock = lock
        }
    }

    private fun releaseMulticastLock() {
        runCatching {
            multicastLock?.let { if (it.isHeld) it.release() }
        }
        multicastLock = null
    }

    private fun registerNetworkCallback() {
        val cm = getSystemService(ConnectivityManager::class.java) ?: return
        val cb = object : ConnectivityManager.NetworkCallback() {
            override fun onAvailable(network: Network) {
                scope.launch { runCatching { node?.notifyNetworkChange() } }
            }

            override fun onLost(network: Network) {
                scope.launch { runCatching { node?.notifyNetworkChange() } }
            }
        }
        if (runCatching { cm.registerDefaultNetworkCallback(cb) }.isSuccess) {
            networkCallback = cb
        }
    }

    private fun unregisterNetworkCallback() {
        val cb = networkCallback ?: return
        networkCallback = null
        runCatching {
            getSystemService(ConnectivityManager::class.java)?.unregisterNetworkCallback(cb)
        }
    }

    private fun startIrohNode() {
        scope.launch {
            runCatching {
                val dataDir = File(filesDir, "lytt-sync").apply { mkdirs() }.absolutePath
                val storageRoot = Environment.getExternalStorageDirectory().absolutePath
                val model = "Phone"
                val directOnly = isDirectOnly(this@LyttSyncService)

                val callback = object : FfiPhoneCallback {
                    override fun onFilesChanged(relPath: String) {
                        val full = File(Environment.getExternalStorageDirectory(), relPath).absolutePath
                        runCatching {
                            MediaScannerConnection.scanFile(this@LyttSyncService, arrayOf(full), null, null)
                        }
                        _syncState.value = _syncState.value.copy(
                            filesVersion = _syncState.value.filesVersion + 1L,
                        )
                    }

                    override fun onConnectionChanged(connectedPeers: Int) {
                        refreshSnapshot()
                        updateNotification(connectedPeers)
                    }

                    override fun getStorageStats(): FfiStorageStats = runCatching {
                        val sf = StatFs(Environment.getExternalStorageDirectory().path)
                        FfiStorageStats(sf.availableBytes, sf.totalBytes)
                    }.getOrElse {
                        FfiStorageStats(-1L, -1L)
                    }
                }

                val opened = LyttNode(dataDir, storageRoot, model, callback)
                node = opened
                opened.startSyncWithMode(directOnly)
                if (node === opened) SharedAudio.attach(opened)
                refreshSnapshot()
            }.onFailure { err ->
                Log.e(TAG, "Failed to start Iroh node", err)
                _syncState.value = _syncState.value.copy(
                    running = false,
                    statusNotice = err.message ?: "Could not start Iroh sync",
                )
            }
        }
    }

    private fun startStatusTicker() {
        scope.launch {
            while (true) {
                refreshSnapshot()
                delay(1000L)
            }
        }
        // Polling a peer must never block that peer's incoming control request.
        scope.launch {
            while (true) {
                val connected = _syncState.value.connectedCount > 0
                if (node != null) PlaybackLink.poll(applicationContext, connected)
                delay(if (connected) 500L else 2000L)
            }
        }
        scope.launch(Dispatchers.Main.immediate) {
            while (true) {
                val connected = _syncState.value.connectedCount > 0
                if (connected) node?.let { active -> runCatching { PlaybackLink.tick(active) } }
                delay(if (connected) 250L else 1000L)
            }
        }
    }

    internal fun refreshSnapshot() {
        val n = node ?: return
        runCatching {
            val st = n.getSyncStatus()
            val peers = n.listPairedPeers().map {
                UiPairedPeer(it.endpointId, it.name, it.lastSeenMs)
            }
            val cur = _syncState.value
            val now = System.currentTimeMillis()
            val secsLeft = if (cur.pairingTicket != null && cur.pairingExpiresAtMs > now) {
                ((cur.pairingExpiresAtMs - now) / 1000L).toInt()
            } else {
                0
            }
            val keepTicket = cur.pairingTicket != null && st.pairingActive && secsLeft > 0
            _syncState.value = cur.copy(
                enabled = isSyncEnabled(this),
                running = st.running,
                directOnly = st.directOnly,
                endpointId = st.endpointId,
                connectedCount = st.connectedPeers,
                directPeers = st.directPeers,
                pairingTicket = if (keepTicket) cur.pairingTicket else null,
                pairingExpiresAtMs = if (keepTicket) cur.pairingExpiresAtMs else 0L,
                pairingSecondsLeft = if (keepTicket) secsLeft else 0,
                peers = peers,
            )
            updateNotification(st.connectedPeers)
        }
    }

    internal fun setDirectOnlyMode(directOnly: Boolean) {
        scope.launch {
            runCatching {
                node?.setDirectOnly(directOnly)
                refreshSnapshot()
            }.onFailure { err ->
                _syncState.value = _syncState.value.copy(statusNotice = err.message)
            }
        }
    }

    internal fun beginPairing(ttlSecs: Long = 180L) {
        scope.launch {
            runCatching {
                val n = node ?: error("Iroh sync is still starting")
                val session = n.beginPairing(ttlSecs)
                val now = System.currentTimeMillis()
                val secs = ((session.expiresAtMs - now).coerceAtLeast(0L) / 1000L).toInt()
                _syncState.value = _syncState.value.copy(
                    pairingTicket = session.ticket,
                    pairingExpiresAtMs = session.expiresAtMs,
                    pairingSecondsLeft = secs,
                    statusNotice = null,
                )
            }.onFailure { err ->
                _syncState.value = _syncState.value.copy(
                    statusNotice = err.message ?: "Could not generate pairing ticket",
                )
            }
        }
    }

    internal fun cancelPairing() {
        scope.launch {
            runCatching { node?.cancelPairing() }
            _syncState.value = _syncState.value.copy(
                pairingTicket = null,
                pairingExpiresAtMs = 0L,
                pairingSecondsLeft = 0,
            )
        }
    }

    internal fun pairWithDesktopTicket(ticket: String) {
        _syncState.value = _syncState.value.copy(statusNotice = "Pairing over Iroh…")
        scope.launch {
            runCatching {
                val n = node ?: error("Iroh sync is still starting")
                val peerName = n.pairWithDesktop(ticket.trim())
                _syncState.value = _syncState.value.copy(
                    statusNotice = "Paired with $peerName",
                )
                refreshSnapshot()
            }.onFailure { err ->
                Log.w(TAG, "Pairing failed", err)
                _syncState.value = _syncState.value.copy(
                    statusNotice = err.message ?: "Pairing failed",
                )
            }
        }
    }

    internal fun revokePeer(endpointId: String) {
        scope.launch {
            runCatching {
                node?.revokePeer(endpointId)
                refreshSnapshot()
            }
        }
    }

    private fun createChannel() {
        val nm = getSystemService(NotificationManager::class.java) ?: return
        val ch = NotificationChannel(CHANNEL_ID, "Lytt Desktop Sync", NotificationManager.IMPORTANCE_MIN).apply {
            setShowBadge(false)
        }
        nm.createNotificationChannel(ch)
    }

    private fun buildNotification(connectedCount: Int): Notification {
        val pi = PendingIntent.getActivity(
            this,
            0,
            Intent(this, MainActivity::class.java),
            PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_IMMUTABLE,
        )
        val text = if (connectedCount > 0) {
            "Connected to desktop over Iroh P2P"
        } else {
            "Listening for paired desktop over Iroh"
        }
        return NotificationCompat.Builder(this, CHANNEL_ID)
            .setSmallIcon(R.drawable.ic_stat_music)
            .setContentTitle("Lytt Sync")
            .setContentText(text)
            .setOngoing(true)
            .setSilent(true)
            .setContentIntent(pi)
            .build()
    }

    private fun updateNotification(connectedCount: Int) {
        val nm = getSystemService(NotificationManager::class.java) ?: return
        nm.notify(NOTIF_ID, buildNotification(connectedCount))
    }

    companion object {
        internal fun homeUpdated() {
            _syncState.value = _syncState.value.copy(filesVersion = _syncState.value.filesVersion + 1)
        }

        private const val TAG = "LyttSync"
        private const val CHANNEL_ID = "lytt_iroh_sync"
        private const val NOTIF_ID = 4202
        private const val PREFS = "lytt_sync_prefs"
        private const val KEY_ENABLED = "enabled"
        private const val KEY_DIRECT_ONLY = "direct_only"

        @Volatile
        private var activeService: LyttSyncService? = null

        private val _syncState = MutableStateFlow(UiSyncState())
        val syncStateFlow: StateFlow<UiSyncState> = _syncState.asStateFlow()

        fun isSyncEnabled(context: Context): Boolean =
            context.getSharedPreferences(PREFS, Context.MODE_PRIVATE).getBoolean(KEY_ENABLED, true)

        fun isDirectOnly(context: Context): Boolean =
            context.getSharedPreferences(PREFS, Context.MODE_PRIVATE).getBoolean(KEY_DIRECT_ONLY, false)

        fun ensureRunning(context: Context) {
            val enabled = isSyncEnabled(context)
            _syncState.value = _syncState.value.copy(
                enabled = enabled,
                directOnly = isDirectOnly(context),
            )
            if (!enabled) return
            val intent = Intent(context.applicationContext, LyttSyncService::class.java)
            runCatching { context.applicationContext.startForegroundService(intent) }
        }

        fun setSyncEnabled(context: Context, enabled: Boolean) {
            context.getSharedPreferences(PREFS, Context.MODE_PRIVATE)
                .edit()
                .putBoolean(KEY_ENABLED, enabled)
                .apply()
            _syncState.value = _syncState.value.copy(enabled = enabled, statusNotice = null)
            val intent = Intent(context.applicationContext, LyttSyncService::class.java)
            if (enabled) {
                runCatching { context.applicationContext.startForegroundService(intent) }
            } else {
                context.applicationContext.stopService(intent)
            }
        }

        fun setDirectOnly(context: Context, directOnly: Boolean) {
            context.getSharedPreferences(PREFS, Context.MODE_PRIVATE)
                .edit()
                .putBoolean(KEY_DIRECT_ONLY, directOnly)
                .apply()
            _syncState.value = _syncState.value.copy(directOnly = directOnly)
            activeService?.setDirectOnlyMode(directOnly)
        }

        fun beginPairing(ttlSecs: Long = 180L) {
            activeService?.beginPairing(ttlSecs)
        }

        fun cancelPairing() {
            activeService?.cancelPairing()
        }

        fun pairWithDesktop(ticket: String) {
            activeService?.pairWithDesktopTicket(ticket)
        }

        fun revokePeer(endpointId: String) {
            activeService?.revokePeer(endpointId)
        }
    }
}
