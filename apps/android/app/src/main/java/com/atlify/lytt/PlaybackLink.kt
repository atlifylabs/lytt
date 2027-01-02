package com.atlify.lytt

import android.content.Context
import android.os.SystemClock
import com.atlify.lytt.ffi.LyttNode
import java.io.File
import kotlinx.coroutines.*
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.sync.withLock
import org.json.JSONArray
import org.json.JSONObject

internal data class PodcastListing(val id: String, val title: String, val show: String, val status: String)

/** One output owns the clock. Queue edits and likes are durable, transport actions are live only. */
internal object PlaybackLink {
    private val worker = CoroutineScope(SupervisorJob() + Dispatchers.IO)
    private val writes = Mutex()
    private val transport = Mutex()
    val remote = MutableStateFlow<PlaybackState?>(null)
    val likes = MutableStateFlow<Set<String>>(emptySet())
    val categories = MutableStateFlow<Map<String, Int>>(emptyMap())
    private var categoriesLoaded = false

    private fun categoryMap(map: JSONObject) = map.keys().asSequence()
        .mapNotNull { id -> map.optInt(id, -1).takeIf { it in 0..2 }?.let { id to it } }.toMap()

    fun categorize(library: List<Track>, choices: Map<String,Int> = categories.value): List<Track> {
        if (choices.isEmpty()) return library
        return library.map { t ->
            val kind = choices[SharedAudio.idOf(t)] ?: return@map t
            t.copy(isPodcast = kind == 1, isAudiobook = kind == 2)
        }
    }
    val episodes = MutableStateFlow<List<PodcastListing>>(emptyList())
    private val requestedEpisodes = mutableMapOf<String, Long>()
    val transferring = MutableStateFlow(false)
    private var app: Context? = null
    private var tracks = emptyMap<String, Track>()
    private var endpoint = ""
    private var token = 0L
    private var generation = 0L
    private var lastReply = 0L
    private var awaitingComputerUntil = 0L
    @Volatile private var seen = 0L
    private var pending: PlaybackState? = null
    private var pendingSeek: Job? = null
    private var localLikes = emptySet<String>()
    private fun preferences(context: Context) = context.getSharedPreferences("listening", Context.MODE_PRIVATE)
    fun key(track: Track): String = SharedAudio.idOf(track) ?: track.path
    private var writesInFlight = 0
    private var lineup: JSONObject? = null

    fun index(context: Context, library: List<Track>) {
        app = context.applicationContext
        tracks = library.mapNotNull { t -> SharedAudio.idOf(t)?.let { it to t } }.toMap()
        val prefs = preferences(context)
        if (!categoriesLoaded) {
            categoriesLoaded = true
            categories.value = runCatching { categoryMap(JSONObject(prefs.getString("categories", "{}") ?: "{}")) }.getOrDefault(emptyMap())
        }
        localLikes = prefs.getStringSet("local-likes", emptySet()).orEmpty().toSet()
        val identified = tracks.filterValues { it.path in localLikes }
        if (identified.isNotEmpty()) {
            localLikes = localLikes - identified.values.map { it.path }.toSet()
            write { node ->
                identified.keys.forEach { node.setLike(it, true) }
                prefs.edit().putStringSet("local-likes", localLikes).apply()
            }
        }
        likes.value = likes.value + localLikes + identified.keys
        seen = 0
        val edit = pending
        if (edit != null) save(edit)
        if (!LyttSyncService.isSyncEnabled(context)) {
            worker.launch { poll(context.applicationContext, false) }
        }
    }

    private fun encode(state: PlaybackState): JSONObject? {
        val queue = state.queueState
        val all = queue.userQueue + queue.upcomingContext
        val ids = all.map { SharedAudio.idOf(it) ?: return null }
        val live = ids.toHashSet()
        val original = queue.originalContextTracks.mapNotNull { SharedAudio.idOf(it) }.filter { it in live }
        return JSONObject().put("items", JSONArray(ids)).put("manual", queue.userQueue.size)
            .put("original", JSONArray(original)).put("name", queue.contextName.take(120))
            .put("shuffle", state.shuffle).put("repeat", state.repeatMode.ordinal)
    }

    private fun decode(data: JSONObject?, playing: Track?, base: PlaybackState): PlaybackState {
        if (data == null && base.currentTrack == playing) return base
        val q = data ?: JSONObject()
        val keys = q.optJSONArray("items") ?: JSONArray()
        val cut = q.optInt("manual").coerceIn(0, keys.length())
        fun resolve(ids: JSONArray, span: IntRange) = span.mapNotNull { tracks[ids.getString(it)] }
        val manual = resolve(keys, 0 until cut).toMutableList()
        val context = resolve(keys, cut until keys.length()).toMutableList()
        val original = q.optJSONArray("original") ?: JSONArray()
        val id = playing?.let { SharedAudio.idOf(it) }
        var current = if (id == null) -1 else manual.indexOfFirst { SharedAudio.idOf(it) == id }
        if (playing != null && current < 0) {
            context.removeAll { it.path == playing.path }
            manual.add(0, playing)
            current = 0
        }
        return base.copy(
            queueState = PlaybackQueueState(
                userQueue = manual, userQueueIndex = current, contextName = q.optString("name"),
                contextTracks = context, originalContextTracks = resolve(original, 0 until original.length()),
            ),
            repeatMode = RepeatMode.entries.getOrElse(q.optInt("repeat")) { RepeatMode.OFF },
            shuffle = q.optBoolean("shuffle"),
        )
    }

    fun changed(before: PlaybackState, after: PlaybackState) {
        if (before.queueState === after.queueState && before.repeatMode == after.repeatMode && before.shuffle == after.shuffle) return
        if (before.repeatMode == after.repeatMode && before.shuffle == after.shuffle &&
            before.userQueue.map { it.path } == after.userQueue.map { it.path } &&
            before.upcomingContext.map { it.path } == after.upcomingContext.map { it.path } &&
            before.contextName == after.contextName) return
        save(after)
    }

    private fun save(state: PlaybackState) {
        val body = encode(state)
        if (app == null || body == null) {
            pending = state
            return
        }
        pending = null
        lineup = body
        write { it.changeLineup(body.toString()) }
    }

    private fun write(change: (LyttNode) -> Unit) {
        val context = app ?: return
        writesInFlight++
        generation++
        worker.launch(start = CoroutineStart.UNDISPATCHED) {
            try {
                writes.withLock { withContext(Dispatchers.IO) { SharedAudio.useNode(context, change) } }
            } catch (e: Exception) {
                SharedAudio.notify(context, "Couldn’t save this library change.")
            } finally {
                withContext(Dispatchers.Main) { writesInFlight--; seen = 0L }
            }
        }
    }

    fun like(track: Track) {
        val context = app ?: return
        val key = key(track)
        val on = key !in likes.value
        likes.value = if (on) likes.value + key else likes.value - key
        if (SharedAudio.idOf(track) != null) {
            write { it.setLike(key, on) }
        } else {
            // Local paths stay inside the app until this track has a catalog identity.
            localLikes = if (on) localLikes + key else localLikes - key
            preferences(context).edit().putStringSet("local-likes", localLikes).apply()
        }
    }

    fun edit(transform: (PlaybackState) -> PlaybackState): Boolean {
        val player = remote.value ?: return false
        val next = transform(player)
        remote.value = next
        save(next)
        return true
    }

    fun select(queue: PlaybackQueueState) {
        val state = remote.value?.copy(queueState = queue) ?: return
        val id = state.currentTrack?.let { SharedAudio.idOf(it) }
        val body = encode(state)
        if (id == null || body == null) {
            app?.let { SharedAudio.notify(it, "Waiting for the library to sync. Try again shortly.") }
            return
        }
        send("select", id = id, queue = body)
    }

    fun seek(position: Long) {
        val session = token
        pendingSeek?.cancel()
        val duration = remote.value?.durationMs ?: return
        val target = position.coerceIn(0L, duration)
        remote.value = remote.value?.copy(positionMs = target)
        pendingSeek = worker.launch(Dispatchers.Main) {
            delay(140)
            if (session == token && remote.value != null) send("seek", target)
        }
    }

    fun send(kind: String, position: Long = 0L, id: String = "", queue: JSONObject? = null): Boolean {
        val context = app ?: return false
        val player = remote.value
        if (player == null && kind != "episode") return false
        if (transferring.value || SystemClock.elapsedRealtime() < awaitingComputerUntil) return true
        // A pause or handoff just after a drag must use the new position.
        // Dispatch it first on the same ordered connection. Track changes
        // discard a delayed seek addressed to the previous session.
        if (kind != "seek" && kind != "episode" && pendingSeek?.isActive == true) {
            pendingSeek?.cancel()
            pendingSeek = null
            if (kind == "play" || kind == "pause" || kind == "take") {
                send("seek", player?.positionMs ?: 0L)
            }
        }
        if (kind == "play" || kind == "pause") {
            remote.value = player?.copy(isPlaying = kind == "play")
        }
        if (kind == "episode") {
            requestedEpisodes[id] = SystemClock.elapsedRealtime()
            episodes.value = episodes.value.map { if (it.id == id) it.copy(status = "queued") else it }
        }
        val target = endpoint
        val track = player?.currentTrack
        if (kind == "take") {
            if (track == null || !canPlay(context, track)) {
                SharedAudio.notify(context, "Connect to Wi-Fi or download this track first.")
                return true
            }
            transferring.value = true
        }
        val cmd = JSONObject().put("kind", kind).put("token", token).put("id", id)
            .put("position", position.coerceAtLeast(0L)).put("queue", queue)
        generation++
        writesInFlight++
        worker.launch(start = CoroutineStart.UNDISPATCHED) {
            try {
                val result = transport.withLock {
                    withContext(Dispatchers.IO) {
                        SharedAudio.useNode(context) { it.controlPlayer(target, cmd.toString()) }
                    }
                }
                withContext(Dispatchers.Main) {
                    if (target != endpoint) return@withContext
                    if (kind == "take" && player != null && track != null) {
                        val state = JSONObject(result)
                        check(state.getString("id") == SharedAudio.idOf(track))
                        PlaybackController.playShared(context, player, state.getLong("position_ms"))
                        remote.value = null
                    } else if (kind == "episode") {
                        SharedAudio.refresh()
                    }
                }
            } catch (e: Exception) {
                if (kind == "episode") withContext(Dispatchers.Main) {
                    requestedEpisodes.remove(id)
                    episodes.value = episodes.value.map { if (it.id == id) it.copy(status = "failed") else it }
                }
                SharedAudio.notify(context, "Couldn’t reach the current player. Check your computer and try again.")
            } finally {
                withContext(Dispatchers.Main) {
                    writesInFlight--
                    if (kind == "take") transferring.value = false
                    seen = 0
                    generation++
                }
            }
        }
        return true
    }

    private fun canPlay(context: Context, track: Track) = File(track.path).isFile ||
        (track.copyInfo?.available == true && AudioPolicy.canStream(context))

    fun disconnect() {
        pendingSeek?.cancel()
        pendingSeek = null
        generation++
        remote.value = null
        endpoint = ""
        awaitingComputerUntil = 0L
        token = 0
        requestedEpisodes.clear()
        episodes.value = emptyList()
        seen = 0
    }

    suspend fun poll(context: Context, connected: Boolean) {
        val start = withContext(Dispatchers.Main) {
            app = context.applicationContext
            if (!connected && endpoint.isNotEmpty()) disconnect()
            generation
        }
        val snapshot = runCatching {
            JSONObject(SharedAudio.useNode(context) { it.listening(seen, connected) })
        }.getOrNull()
        withContext(Dispatchers.Main.immediate) {
            if (generation != start || transferring.value || writesInFlight > 0) return@withContext
            if (snapshot == null) {
                if (SystemClock.elapsedRealtime() - lastReply > 5000L) disconnect()
                return@withContext
            }
            if (pendingSeek?.isActive == true) return@withContext
            lastReply = SystemClock.elapsedRealtime()
            if (snapshot.isNull("now") && lastReply < awaitingComputerUntil) return@withContext
            awaitingComputerUntil = 0L
            endpoint = if (connected) snapshot.optString("peer") else ""
            token = snapshot.optLong("token")
            if (requestedEpisodes.any { lastReply - it.value >= 10_000L } && snapshot.isNull("episodes")) {
                requestedEpisodes.entries.removeAll { lastReply - it.value >= 10_000L }
                seen = 0L
                return@withContext
            }
            val revision = snapshot.getLong("revision")
            val changed = seen != revision
            if (changed && snapshot.isNull("likes")) return@withContext
            seen = revision
            snapshot.optJSONObject("categories")?.let { map ->
                val next = categoryMap(map)
                if (categories.value != next) {
                    categoriesLoaded = true
                    categories.value = next
                    preferences(context).edit().putString("categories", map.toString()).apply()
                }
            }
            snapshot.optJSONObject("likes")?.let { map ->
                likes.value = map.keys().asSequence().filter { map.optBoolean(it) }.toSet() + localLikes
            }
            snapshot.optJSONArray("episodes")?.let { list ->
                episodes.value = if (!connected) emptyList() else List(list.length()) { i ->
                    val e = list.getJSONObject(i)
                    val id = e.getString("id")
                    val status = e.getString("status")
                    val request = requestedEpisodes[id]
                    val awaiting = request != null && status == "available" && lastReply - request < 10_000L
                    if (request != null && !awaiting && (status == "available" || status == "failed")) {
                        requestedEpisodes.remove(id)
                    }
                    PodcastListing(id, e.getString("title"), e.getString("show"), if (awaiting) "queued" else status)
                }
                if (requestedEpisodes.keys.retainAll(episodes.value.map { it.id }.toSet())) SharedAudio.refresh()
            }
            val local = PlaybackController.state.value
            val data = snapshot.optJSONObject("queue")
            if (data != null && pending == null) lineup = data
            val now = snapshot.optJSONObject("now")
            val track = now?.let { tracks[it.getString("id")] }
            if (now != null && track != null && (now.getBoolean("playing") || !local.isPlaying)) {
                if (local.currentTrack != null) PlaybackController.releaseOutput()
                val previous = remote.value
                val base = if (!changed && previous?.currentTrack?.path == track.path) previous
                    else decode(lineup, track, PlaybackState())
                val stream = snapshot.optJSONObject("stream")
                val spans = stream?.optJSONArray("ranges")
                val buffered = if (spans == null) emptyList() else List(spans.length()) { i ->
                    val pair = spans.getJSONArray(i)
                    pair.getInt(0) / 1_000_000f to pair.getInt(1) / 1_000_000f
                }
                remote.value = base.copy(isPlaying = now.getBoolean("playing"),
                    streamSource = stream?.optString("source").orEmpty(), buffered = buffered,
                    positionMs = now.getLong("position_ms"), durationMs = now.getLong("duration_ms"))
            } else {
                val wasRemote = remote.value != null
                remote.value = null
                if ((data != null || wasRemote) && pending == null) {
                    PlaybackController.applyShared(decode(lineup, local.currentTrack, local))
                }
            }
        }
    }

    /** Called on the player thread independently of the outbound RPC. */
    fun tick(node: LyttNode) {
        publish(node)
        val json = node.nextControl()
        if (json.isEmpty()) return
        val event = JSONArray(json)
        val accepted = runCatching { receive(event.getJSONObject(1)) }.getOrDefault(false)
        publish(node)
        node.finishControl(event.getLong(0), accepted)
    }

    private fun publish(node: LyttNode) {
        val state = PlaybackController.state.value
        val id = state.currentTrack?.let { SharedAudio.idOf(it) }.orEmpty()
        val pos = if (state.isPlaying) PlaybackController.currentPositionMs() else state.positionMs
        val window = SharedAudio.buffer.value?.takeIf { it.id == id }
        val spans = JSONArray()
        window?.ranges()?.forEach { (a, b) ->
            spans.put(JSONArray().put((a * 1_000_000).toInt()).put((b * 1_000_000).toInt()))
        }
        node.publishStream(if (id.isEmpty()) "" else JSONObject().put("id", id)
            .put("source", window?.source ?: "local").put("ranges", spans).toString())
        if (node.publishPlayback(id, pos, state.durationMs, state.isPlaying)) PlaybackController.releaseOutput()
    }

    private fun receive(cmd: JSONObject): Boolean {
        val context = app ?: return false
        val service = PlaybackController.service ?: return false
        val current = PlaybackController.state.value
        if (remote.value != null || current.currentTrack == null) return false
        generation++
        when (cmd.getString("kind")) {
            "take" -> {
                // The computer starts after we release the output and reply.
                // Keep Now Playing mounted during that round trip.
                awaitingComputerUntil = SystemClock.elapsedRealtime() + 2_500L
                remote.value = current.copy(isPlaying = false, streamSource = "", buffered = emptyList())
                PlaybackController.releaseOutput()
            }
            "pause" -> if (current.isPlaying) service.togglePlayPause()
            "play" -> if (!current.isPlaying) service.togglePlayPause()
            "seek" -> service.seekTo(cmd.getLong("position"))
            "previous" -> service.skipPrevious()
            "next" -> service.skipNext()
            "select" -> {
                val track = tracks[cmd.getString("id")] ?: return false
                if (!canPlay(context, track)) return false
                val next = decode(cmd.optJSONObject("queue") ?: lineup, track, current)
                service.playShared(next, null)
                save(next)
            }
            else -> return false
        }
        return true
    }
}
