package com.atlify.lytt

import android.content.Context
import android.media.MediaDataSource
import android.os.Environment
import android.widget.Toast
import com.atlify.lytt.ffi.FfiPhoneCallback
import com.atlify.lytt.ffi.FfiStorageStats
import com.atlify.lytt.ffi.LyttNode
import java.io.File
import java.io.IOException
import kotlinx.coroutines.*
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.sync.withLock
import org.json.JSONArray
import org.json.JSONObject

data class AudioCopy(
    val id: String,
    val size: Long,
    val downloaded: Boolean,
    val computer: Boolean,
    val home: Boolean,
    val backedUp: Boolean,
) {
    val available get() = downloaded || computer || home
    val label get() = when {
        downloaded -> "Downloaded"
        computer -> "From computer"
        home -> "From Heim"
        backedUp -> "Heim offline"
        else -> "Computer offline"
    }
}

internal data class BackupSource(val id: String, val backedUp: Boolean)

internal object SharedAudio {
    private val worker = CoroutineScope(SupervisorJob() + Dispatchers.IO)
    private val catalogLock = Mutex()
    private val downloads = Mutex()
    private val leases = mutableMapOf<LyttNode, Int>()
    private val retired = mutableSetOf<LyttNode>()
    private var live: LyttNode? = null
    private var standalone: LyttNode? = null
    val pending = MutableStateFlow<Set<String>>(emptySet())
    val sources = MutableStateFlow<Map<String, BackupSource>>(emptyMap())
    val cards = MutableStateFlow<List<Track>>(emptyList())
    val status = MutableStateFlow("")
    val revision = MutableStateFlow(0L)
    private val ignored = object : FfiPhoneCallback {
        override fun onFilesChanged(relPath: String) = Unit
        override fun onConnectionChanged(connectedPeers: Int) = Unit
        override fun getStorageStats() = FfiStorageStats(-1L, -1L)
    }

    @Synchronized fun attach(n: LyttNode) { live = n; refresh() }
    @Synchronized fun detach(n: LyttNode) { if (live === n) live = null }
    @Synchronized fun retire(n: LyttNode) {
        if (leases.containsKey(n)) retired.add(n) else n.close()
    }

    // Never close a native node while Android has an outstanding read.
    @Synchronized private fun acquire(context: Context): LyttNode {
        val n = live ?: standalone ?: LyttNode(
            File(context.filesDir, "lytt-sync").absolutePath,
            Environment.getExternalStorageDirectory().absolutePath, "Phone", ignored
        ).also { standalone = it }
        leases[n] = (leases[n] ?: 0) + 1
        return n
    }
    @Synchronized private fun release(n: LyttNode) {
        val left = leases.getValue(n) - 1
        if (left > 0) leases[n] = left else {
            leases.remove(n)
            if (retired.remove(n)) n.close()
        }
    }
    private inline fun <T> useNode(context: Context, run: (LyttNode) -> T): T {
        val n = acquire(context)
        return try { run(n) } finally { release(n) }
    }

    fun root(context: Context) = File(context.filesDir, "lytt-sync/audio/heim")
    fun enabled(context: Context) = File(root(context), "enabled").isFile
    fun refresh() { revision.value += 1 }

    fun enable(context: Context, on: Boolean) {
        val app = context.applicationContext
        worker.launch {
            runCatching { useNode(app) { it.enableAudio(on) } }
                .onFailure { notify(app, "Couldn’t change audio access. Check Heim.") }
            if (!enabled(app)) sources.value = emptyMap()
            status.value = if (enabled(app)) "Checking Heim…" else "Paused"
            refresh()
        }
    }

    suspend fun check(context: Context, tracks: List<Track>, sync: Boolean) = withContext(Dispatchers.IO) {
        catalogLock.withLock {
            // Standalone playback needs neither a network identity nor a full
            // fingerprint pass over the phone's music.
            if (!enabled(context) && synchronized(this@SharedAudio) { live == null } &&
                !File(context.filesDir, "lytt-sync/catalog.db").isFile
            ) return@withLock
            val root = Environment.getExternalStorageDirectory().absolutePath + "/"
            val files = JSONArray()
            for (t in tracks) {
                if (t.copyInfo != null || !t.path.startsWith(root)) continue
                val folder = t.path.removePrefix(root).substringBefore('/')
                if (folder !in listOf("Music","Podcasts","Audiobooks")) continue
                files.put(JSONObject().apply {
                    put("path", t.path)
                    put("title", t.title)
                    put("artist", t.artist)
                    put("secs", t.durationMs / 1000)
                    put("category", if (t.isAudiobook) 2 else if (t.isPodcast) 1 else 0)
                })
            }
            try {
                val result = JSONObject(useNode(context) { it.audioCatalog(files.toString(), sync) })
                ensureActive()
                val indexed = result.optJSONArray("sources")
                sources.value = if (indexed != null && enabled(context)) buildMap {
                    for (i in 0 until indexed.length()) {
                        val entry = indexed.getJSONObject(i)
                        put(entry.getString("path"), BackupSource(entry.getString("id"), entry.getBoolean("backed_up")))
                    }
                } else emptyMap()
                val list = result.getJSONArray("tracks")
                val states = TrackStateStore(context).use { it.allStates() }
                cards.value = List(list.length()) { index ->
                    val row = list.getJSONObject(index)
                    val t = row.getJSONObject("track")
                    val id = t.getString("id")
                    val path = row.getString("path")
                    val st = states[path]
                    val category = t.getInt("category")
                    Track(
                        id = -1L - id.take(15).toLong(16), path = path, album = "",
                        title = st?.titleOverride ?: t.getString("title"),
                        artist = st?.artistOverride ?: t.getString("artist"),
                        durationMs = t.optLong("secs", 0L) * 1000L, dateAddedSec = 0L, folder = "Library",
                        isPodcast = category == 1, isAudiobook = category == 2,
                        isListened = st?.isListened ?: false, positionMs = st?.positionMs ?: 0L,
                        copyInfo = AudioCopy(id, t.getLong("size"), row.getBoolean("downloaded"),
                            row.getBoolean("computer"), row.getBoolean("home"), row.getBoolean("backed_up")),
                    )
                }
                if (sync && enabled(context)) {
                    status.value = if (result.optBoolean("error")) "Sync incomplete · Check Heim and storage" else "Connected"
                }
            } catch (e: CancellationException) {
                throw e
            } catch (_: Exception) {
                status.value = "Couldn’t refresh the shared library"
            }
        }
    }

    fun backup(context: Context, source: BackupSource) {
        val app = context.applicationContext
        synchronized(this) {
            if (source.id in pending.value || source.backedUp || !enabled(app)) return
            pending.value += source.id
        }
        worker.launch {
            try {
                catalogLock.withLock {
                    useNode(app) { it.backupAudio(source.id) }
                }
                notify(app, "Backed up to Heim")
            } catch (_: Exception) {
                notify(app, "Couldn’t back up this track. Check Heim and available storage.")
            } finally {
                synchronized(this@SharedAudio) { pending.value -= source.id }
                refresh()
            }
        }
    }

    fun changeDownload(context: Context, track: Track) {
        val copy = track.copyInfo ?: return
        val app = context.applicationContext
        synchronized(this) {
            if (copy.id in pending.value) return
            pending.value += copy.id
        }
        worker.launch {
            try {
                downloads.withLock {
                    useNode(app) { n ->
                        if (copy.downloaded) n.removeDownload(copy.id) else n.downloadAudio(copy.id)
                    }
                }
                notify(app, if (copy.downloaded) "Removed download" else "Downloaded for offline listening")
            } catch (_: Exception) {
                notify(app, if (copy.downloaded) "Keeping this copy. Check the other device." else "Couldn’t download. Check the connection and free space.")
            } finally {
                synchronized(this@SharedAudio) { pending.value -= copy.id }
                refresh()
            }
        }
    }

    fun notify(context: Context, text: String) {
        worker.launch(Dispatchers.Main) { Toast.makeText(context, text, Toast.LENGTH_SHORT).show() }
    }

    // MediaPlayer calls readAt on its own worker. Rust fetches and verifies
    // only the requested parts, with the same bounded cache as desktop.
    class Source(context: Context, private val copy: AudioCopy) : MediaDataSource() {
        private val app = context.applicationContext
        private var node: LyttNode? = null
        private var key = -1L
        @Volatile private var closed = false
        override fun getSize() = copy.size
        @Synchronized override fun readAt(position: Long, buffer: ByteArray, offset: Int, size: Int): Int {
            if (closed || position >= copy.size) return -1
            if (size == 0) return 0
            try {
                val n = node ?: acquire(app).also { node = it }
                if (key < 0) key = n.openTrack(copy.id)
                val bytes = n.readTrack(key, position, minOf(size, 128 * 1024))
                if (bytes.isEmpty()) return -1
                bytes.copyInto(buffer, offset)
                return bytes.size
            } catch (e: Exception) {
                throw IOException("Audio unavailable", e)
            }
        }
        override fun close() {
            closed = true
            worker.launch {
                synchronized(this@Source) {
                    node?.let {
                        node = null
                        try { if (key >= 0) it.closeTrack(key) } finally { release(it) }
                    }
                }
            }
        }
    }
}
