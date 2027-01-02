package com.atlify.lytt

import android.content.Context
import android.net.Uri
import com.atlify.lytt.ffi.FfiPhoneCallback
import com.atlify.lytt.ffi.FfiStorageStats
import com.atlify.lytt.ffi.LyttNode
import java.io.ByteArrayOutputStream
import java.io.File
import kotlinx.coroutines.*
import kotlinx.coroutines.flow.MutableStateFlow
import org.json.JSONArray

/** A short-lived client, independent of the optional live desktop service. */
internal object LyttHome {
    val state = MutableStateFlow(HeimState())
    private val worker = CoroutineScope(SupervisorJob() + Dispatchers.IO.limitedParallelism(1))
    private var pending: Job? = null
    private val callback = object : FfiPhoneCallback {
        override fun onFilesChanged(relPath: String) = Unit
        override fun onConnectionChanged(connectedPeers: Int) = Unit
        override fun getStorageStats() = FfiStorageStats(-1L, -1L)
    }

    @Synchronized
    fun schedule(context: Context, edited: Boolean = false) {
        val app = context.applicationContext
        pending?.cancel()
        pending = worker.launch {
            if (edited) delay(5_000)
            if (File(app.filesDir, "lytt-sync/heim/enabled").isFile) run(app, "sync")
        }
    }

    fun action(context: Context, name: String, uri: Uri? = null) {
        val app = context.applicationContext
        worker.launch { run(app, name, uri) }
    }

    private fun run(app: Context, name: String, uri: Uri? = null) {
        val before = state.value
        val root = File(app.filesDir, "lytt-sync")
        if (name == "load" && !File(root, "heim/membership.json").isFile) return
        if (name == "sync" && !File(root, "heim/enabled").isFile) return
        state.value = before.copy(busy = true, status = if (name == "sync") "Checking Heim…" else "Updating…")
        try {
            // Opening the native client does not start peer discovery or a listener.
            LyttNode(root.absolutePath, "", "Lytt", callback).use { n ->
                var message = ""
                when (name) {
                    "import" -> {
                        val bytes = app.contentResolver.openInputStream(requireNotNull(uri))!!.use { input ->
                            val out = ByteArrayOutputStream()
                            val buf = ByteArray(1024)
                            while (true) {
                                val count = input.read(buf)
                                if (count < 0) break
                                require(count > 0 && out.size() + count <= 16_384)
                                out.write(buf, 0, count)
                            }
                            out.toByteArray()
                        }
                        try { n.importHeim(bytes) } finally { bytes.fill(0) }
                    }
                    "pause" -> n.enableHeim(false)
                    "enable" -> n.enableHeim(true)
                }
                if ((name == "sync" || name == "enable") && n.heimEnabled()) {
                    TrackStateStore(app).use { store ->
                        val result = JSONArray(n.syncHeim(store.snapshotForHome()))
                        if (store.receiveHome(result.getJSONObject(1))) LyttSyncService.homeUpdated()
                        val report = result.getJSONObject(0)
                        val more = report.getBoolean("more")
                        message = if (more) "Catching up…" else "Stored " + report.getInt("sent") + " · Read " + report.getInt("received")
                        if (more) schedule(app, edited = true)
                    }
                }
                val on = n.heimEnabled()
                state.value = HeimState(n.heimDevice(), on, message.ifEmpty { if (on) "Ready" else "Paused" })
            }
        } catch (_: Exception) {
            val message = when (name) {
                "import" -> "Check setup file or expiry"
                else -> "Waiting for Heim · Changes saved here"
            }
            state.value = before.copy(enabled = File(root, "heim/enabled").isFile,
                busy = false, status = message)
        }
    }
}
