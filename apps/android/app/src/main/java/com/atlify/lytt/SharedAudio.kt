package com.atlify.lytt

import android.content.Context
import android.media.MediaDataSource
import android.os.Environment
import android.widget.Toast
import com.atlify.lytt.ffi.FfiDownloadProgress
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

internal data class BackupSource(val id: String, val backedUp: Boolean, val size: Long)

internal object SharedAudio {
    val myStorage = MutableStateFlow<DevicePlan?>(null)
    val computerStorage = MutableStateFlow<DevicePlan?>(null)
    val savingPlan = MutableStateFlow(false)
    val downloadStatus = MutableStateFlow("")
    private val planLock = Mutex()
    private fun readStorage(context: Context, peer: Boolean, plan: DevicePlan? = null) =
        DevicePlan.parse(useNode(context) { it.storagePlan(peer, AudioPolicy.automatic(context), plan?.json().orEmpty()) })
    suspend fun refreshStorage(context: Context, connected: Boolean) = withContext(Dispatchers.IO) {
        planLock.withLock {
            myStorage.value = runCatching { readStorage(context, false) }.getOrNull()
            computerStorage.value = if (connected) runCatching { readStorage(context, true) }.getOrNull() else null
        }
    }
    fun updateStorage(context: Context, plan: DevicePlan, peer: Boolean = false) {
        if (!savingPlan.compareAndSet(false, true)) return
        val app = context.applicationContext
        worker.launch {
            try {
                planLock.withLock {
                    val current = readStorage(app, peer, plan)
                    if (peer) computerStorage.value = current else {
                        myStorage.value = current
                        batchStatus.value = ""
                        downloadStatus.value = ""
                        refresh()
                    }
                }
            } catch (_: Exception) {
                notify(app,"Couldn’t save. Check the latest settings and connection.")
            } finally { savingPlan.value = false }
        }
    }

    fun idOf(track: Track) = track.copyInfo?.id ?: sources.value[track.path]?.id

    private val worker = CoroutineScope(SupervisorJob() + Dispatchers.IO)
    private val catalogLock = Mutex()
    private val downloads = Mutex()
    private val leases = mutableMapOf<LyttNode, Int>()
    private val retired = mutableSetOf<LyttNode>()
    private var live: LyttNode? = null
    private var standalone: LyttNode? = null
    val progress = MutableStateFlow<Map<String, Int>>(emptyMap())
    val buffer = MutableStateFlow<StreamWindow?>(null)
    private val activeSource = java.util.concurrent.atomic.AtomicReference<Source?>(null)
    val batchStatus = MutableStateFlow("")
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
    internal fun <T> useNode(context: Context, run: (LyttNode) -> T): T {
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
                val plan = planLock.withLock { readStorage(context, false).also { myStorage.value = it } }
                val result = JSONObject(useNode(context) { it.audioCatalog(files.toString(), sync) })
                ensureActive()
                val indexed = result.optJSONArray("sources")
                sources.value = if (indexed != null) buildMap {
                    for (i in 0 until indexed.length()) {
                        val entry = indexed.getJSONObject(i)
                        put(entry.getString("path"), BackupSource(entry.getString("id"), entry.getBoolean("backed_up"), entry.getLong("size")))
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
                if (plan.automatic && pending.value.isEmpty()) {
                    val excluded = result.optJSONArray("excluded")
                    val ignoredIds = if (excluded == null) emptySet() else (0 until excluded.length()).map { excluded.getString(it) }.toSet()
                    val budget = remainingBudget(context, plan)
                    val candidates = cards.value.filter {
                        val copy = it.copyInfo
                        copy != null && !copy.downloaded && copy.id !in ignoredIds
                    }
                    val next = retryOrder(candidates, downloadCursor) { it.copyInfo!!.id }.firstOrNull {
                        val copy = it.copyInfo!!
                        copy.available && copy.size in 1..budget
                    }
                    when {
                        candidates.isEmpty() -> downloadStatus.value = "All available downloads saved"
                        !AudioPolicy.localRoute(context) -> downloadStatus.value = "Waiting for Wi-Fi"
                        next == null -> downloadStatus.value = "Waiting for a source or more space"
                        else -> {
                            downloadStatus.value = "Downloading for offline listening"
                            changeDownload(context, next, automatic = true)
                        }
                    }
                }
                if (sync && enabled(context)) {
                    if (!result.optBoolean("error") && plan.backup) {
                        backUpBatch(context.applicationContext)
                    }
                    status.value = if (result.optBoolean("error")) "Sync incomplete · Check Heim and storage" else "Connected"
                }
            } catch (e: CancellationException) {
                throw e
            } catch (_: Exception) {
                status.value = "Couldn’t refresh the shared library"
            }
        }
    }

    // Runs under catalogLock on the IO dispatcher. Each file is separately
    // acknowledged, so changing settings never starts another transfer.
    fun backupCandidates(index: Map<String, BackupSource>, library: List<Track>) =
        (index.values + library.mapNotNull { it.copyInfo?.takeIf { c -> c.downloaded } }
            .map { BackupSource(it.id, it.backedUp, it.size) })
            .distinctBy { it.id }.filterNot { it.backedUp }

    // Advance past a failed item on the next pass. A broken file should
    // neither keep other tracks waiting nor start an unbounded retry loop.
    private var backupCursor: String? = null
    @Volatile private var downloadCursor: String? = null

    internal fun <T> retryOrder(items: List<T>, cursor: String?, id: (T) -> String): List<T> {
        val start = if (cursor == null) 0 else items.indexOfFirst { id(it) == cursor } + 1
        return if (start in 1 until items.size) items.drop(start) + items.take(start) else items
    }

    private suspend fun backUpBatch(app: Context) {
        val missing = backupCandidates(sources.value, cards.value)
        if (missing.isEmpty()) {
            batchStatus.value = ""
            return
        }
        var saved = 0
        var failed = 0
        for (source in retryOrder(missing, backupCursor) { it.id }.take(8)) {
            currentCoroutineContext().ensureActive()
            if (!enabled(app) || !readStorage(app, false).backup) return
            if (!AudioPolicy.localRoute(app)) {
                batchStatus.value = "Waiting for Wi-Fi"
                return
            }
            try {
                batchStatus.value = "Backing up · ${missing.size - saved} left"
                useNode(app) { it.backupAudio(source.id) }
                saved++
            } catch (_: Exception) {
                currentCoroutineContext().ensureActive()
                backupCursor = source.id
                failed++
                if (failed >= 2) break
            }
        }
        batchStatus.value = when {
            failed > 0 -> "Backup interrupted · Will retry on Wi-Fi"
            missing.size == saved -> ""
            else -> "${missing.size - saved} left"
        }
        if (saved > 0) refresh()
    }

    private fun remainingBudget(context: Context, plan: DevicePlan): Long {
        val used = cards.value.sumOf { it.copyInfo?.takeIf { copy -> copy.downloaded }?.size ?: 0L }
        return minOf(plan.bytes - used, context.filesDir.usableSpace - 256L * 1024 * 1024)
    }

    fun changeDownload(context: Context, track: Track, automatic: Boolean = false) {
        val copy = track.copyInfo ?: return
        val app = context.applicationContext
        synchronized(this) {
            if (copy.id in pending.value) return
            pending.value += copy.id
        }
        worker.launch {
            var completed = false
            try {
                downloads.withLock {
                    if (automatic) {
                        val plan = readStorage(app, false)
                        if (!AudioPolicy.localRoute(app) || !plan.automatic ||
                            copy.size !in 1..remainingBudget(app, plan)) return@launch
                    }
                    useNode(app) { n ->
                        if (copy.downloaded) n.removeDownload(copy.id) else {
                            progress.value = progress.value + (copy.id to 0)
                            n.downloadAudio(copy.id, object : FfiDownloadProgress {
                                override fun transferred(done: Long, total: Long) {
                                    progress.value = progress.value + (copy.id to ((done * 100 / total).toInt()))
                                }
                            })
                        }
                    }
                }
                if (!copy.downloaded) activeSource.get()?.promote(copy.id)
                completed = true
                if (automatic) downloadCursor = null
            } catch (_: Exception) {
                if (automatic) {
                    downloadCursor = copy.id
                    downloadStatus.value = "Retrying when the library refreshes"
                } else notify(app, if (copy.downloaded) "Keeping this copy. Check the other device." else "Couldn’t download. Check the connection and free space.")
            } finally {
                progress.value = progress.value - copy.id
                synchronized(this@SharedAudio) { pending.value -= copy.id }
                if (completed || !automatic) refresh()
            }
        }
    }

    fun notify(context: Context, text: String) {
        worker.launch(Dispatchers.Main) { Toast.makeText(context, text, Toast.LENGTH_SHORT).show() }
    }

    // MediaPlayer calls readAt on its own worker. Rust fetches and verifies
    // only the requested parts, with the same bounded cache as desktop.
    class Source(context: Context, private val copy: AudioCopy, private val saved: File) : MediaDataSource() {
        init { activeSource.set(this) }
        private var local: java.io.RandomAccessFile? = null
        private fun releaseStream() {
            val live = node ?: return
            node = null
            try { if (key >= 0) live.closeTrack(key) } finally { release(live) }
        }
        private val app = context.applicationContext
        private var node: LyttNode? = null
        private var key = -1L
        @Volatile private var closed = false
        private var window: StreamWindow? = null
        @Volatile var blocked = false
            private set
        @Synchronized fun promote(id: String) {
            if (closed || id != copy.id || local != null) return
            if (!saved.isFile || saved.length() != copy.size) return
            local = runCatching { java.io.RandomAccessFile(saved, "r") }.getOrNull() ?: return
            if (activeSource.get() === this) SharedAudio.buffer.compareAndSet(window, null)
            releaseStream()
        }

        override fun getSize() = copy.size
        @Synchronized override fun readAt(position: Long, buffer: ByteArray, offset: Int, size: Int): Int {
            if (closed || position >= copy.size) return -1
            if (size == 0) return 0
            try {
                // Only the verified file is published at this path. MediaPlayer
                // keeps its decoder, precise byte offset and already queued audio.
                if (local == null) promote(copy.id)
                local?.let {
                    if (it.filePointer != position) it.seek(position)
                    return it.read(buffer, offset, size)
                }
                val n = node ?: acquire(app).also { node = it }
                // Check each new range, including a network change during playback.
                val cached = window
                if (cached == null || position / cached.partBytes !in cached.parts) {
                    if (!AudioPolicy.canStream(app)) {
                        blocked = true
                        throw IOException("Streaming requires Wi-Fi")
                    }
                }
                if (key < 0) {
                    key = n.openTrack(copy.id)
                    window = StreamWindow(copy.id, copy.size, n.audioPartBytes(), source = n.trackSource(key), capacity = 8)
                }
                val bytes = n.readTrack(key, position, minOf(size, 128 * 1024))
                if (bytes.isEmpty()) return -1
                window = window?.read(position)
                if (!closed && activeSource.get() === this) SharedAudio.buffer.value = window
                bytes.copyInto(buffer, offset)
                return bytes.size
            } catch (e: Exception) {
                throw IOException("Audio unavailable", e)
            }
        }
        override fun close() {
            closed = true
            if (activeSource.compareAndSet(this, null)) SharedAudio.buffer.compareAndSet(window, null)
            worker.launch {
                synchronized(this@Source) {
                    local?.close()
                    local = null
                    releaseStream()
                }
            }
        }
    }
}
