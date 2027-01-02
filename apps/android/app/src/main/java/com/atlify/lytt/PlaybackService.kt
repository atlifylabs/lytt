package com.atlify.lytt

import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.app.Service
import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.content.IntentFilter
import android.media.AudioAttributes
import android.media.AudioFocusRequest
import android.media.AudioManager
import android.media.MediaPlayer
import android.os.Handler
import android.os.IBinder
import android.os.Looper
import android.os.PowerManager
import android.support.v4.media.MediaMetadataCompat
import android.support.v4.media.session.MediaSessionCompat
import android.support.v4.media.session.PlaybackStateCompat
import androidx.core.app.NotificationCompat
import androidx.media.app.NotificationCompat.MediaStyle
import androidx.media.session.MediaButtonReceiver
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow

data class PlaybackState(
    val queueState: PlaybackQueueState = PlaybackQueueState(),
    val isPlaying: Boolean = false,
    val positionMs: Long = 0L,
    val durationMs: Long = 0L,
    val repeatMode: RepeatMode = RepeatMode.OFF,
    val shuffle: Boolean = false,
    val speed: Float = 1.0f,
    val stateVersion: Long = 0L,
    val streamSource: String = "",
    val buffered: List<Pair<Float, Float>> = emptyList(),
) {
    val currentTrack: Track? get() = queueState.currentTrack
    val userQueue: List<Track> get() = queueState.userQueue
    val userQueueIndex: Int get() = queueState.userQueueIndex
    val contextName: String get() = queueState.contextName
    val upcomingContext: List<Track> get() = queueState.upcomingContext
}

object PlaybackController {
    private val _state = MutableStateFlow(PlaybackState())
    val state: StateFlow<PlaybackState> = _state.asStateFlow()

    @Volatile
    internal var service: PlaybackService? = null

    @Volatile
    internal var pendingStart: (() -> Unit)? = null

    internal fun updateState(transform: (PlaybackState) -> PlaybackState) {
        val previous = _state.value
        _state.value = transform(previous)
        PlaybackLink.changed(previous, _state.value)
    }

    internal fun applyShared(state: PlaybackState) { _state.value = state }

    internal fun releaseOutput() {
        service?.releaseOutput()
        val state = _state.value
        applyShared(state.copy(queueState = state.queueState.copy(userQueueIndex = -1),
            isPlaying = false, positionMs = 0L, durationMs = 0L))
    }

    private fun runOrStartService(context: Context, action: (PlaybackService) -> Unit) {
        val svc = service
        if (svc != null) {
            action(svc)
        } else {
            pendingStart = { service?.let(action) }
            context.startForegroundService(Intent(context, PlaybackService::class.java))
        }
    }

    fun playContext(context: Context, contextName: String, tracks: List<Track>, startIndex: Int) {
        if (tracks.isEmpty()) return
        val idx = startIndex.coerceIn(0, tracks.lastIndex)
        PlaybackLink.remote.value?.let {
            PlaybackLink.select(QueueLogic.startContext(it.queueState, contextName, tracks, idx, it.shuffle))
            return
        }
        runOrStartService(context) { it.playContext(contextName, tracks, idx) }
    }

    internal fun playShared(context: Context, state: PlaybackState, position: Long) {
        // Keep a visible track while the service starts. Dropping to an
        // empty player for one frame pops Now Playing off the back stack.
        val local = state.copy(isPlaying = false, positionMs = position,
            streamSource = "", buffered = emptyList())
        if (service == null) applyShared(local)
        runOrStartService(context) { it.playShared(local, position) }
    }

    fun playNext(context: Context, track: Track) {
        if (PlaybackLink.edit { it.copy(queueState = QueueLogic.playNext(it.queueState, track).first) }) return
        runOrStartService(context) { it.playNextTrack(track) }
    }

    fun addToQueue(context: Context, track: Track) {
        if (PlaybackLink.edit { it.copy(queueState = QueueLogic.enqueue(it.queueState, track).first) }) return
        runOrStartService(context) { it.enqueueTrack(track) }
    }

    fun togglePlayPause() {
        if (!PlaybackLink.send(if (PlaybackLink.remote.value?.isPlaying == true) "pause" else "play")) service?.togglePlayPause()
    }
    fun next() { if (!PlaybackLink.send("next")) service?.skipNext() }
    fun previous() { if (!PlaybackLink.send("previous")) service?.skipPrevious() }
    fun seekBy(deltaMs: Long) {
        val peer = PlaybackLink.remote.value
        if (peer != null) seekTo((peer.positionMs + deltaMs).coerceIn(0L, peer.durationMs))
        else service?.seekBy(deltaMs)
    }
    fun seekTo(posMs: Long) {
        if (PlaybackLink.remote.value != null) PlaybackLink.seek(posMs) else service?.seekTo(posMs)
    }
    fun restartTrack() { if (!PlaybackLink.send("seek", 0)) service?.restartTrack() }
    fun cycleRepeatMode() {
        if (!PlaybackLink.edit { it.copy(repeatMode = it.repeatMode.next()) }) service?.cycleRepeatMode()
    }
    fun toggleShuffle() {
        if (!PlaybackLink.edit { it.copy(shuffle = !it.shuffle, queueState = QueueLogic.setShuffle(it.queueState, !it.shuffle)) }) service?.toggleShuffle()
    }
    fun cycleSpeed() { service?.cycleSpeed() }
    fun jumpToUserQueue(index: Int) {
        val peer = PlaybackLink.remote.value
        if (peer != null) QueueLogic.jumpToUserQueue(peer.queueState, index)?.let(PlaybackLink::select)
        else service?.jumpToUserQueue(index)
    }
    fun jumpToUpcomingContext(offset: Int) {
        val peer = PlaybackLink.remote.value
        if (peer != null) QueueLogic.jumpToUpcomingContext(peer.queueState, offset)?.let(PlaybackLink::select)
        else service?.jumpToUpcomingContext(offset)
    }
    fun moveUserQueueItem(from: Int, to: Int) {
        if (PlaybackLink.edit { it.copy(queueState = QueueLogic.moveUserQueueItem(it.queueState, from, to)) }) return
        updateState { it.copy(queueState = QueueLogic.moveUserQueueItem(it.queueState, from, to)) }
    }
    fun removeUserQueueItem(index: Int) {
        if (PlaybackLink.edit { st ->
            if (st.userQueueIndex == index) st else st.copy(queueState = QueueLogic.removeUserQueueItem(st.queueState, index, st.repeatMode).first)
        }) return
        service?.removeUserQueueItem(index) ?: updateState { st ->
            val (next, removedCurrent) = QueueLogic.removeUserQueueItem(st.queueState, index, st.repeatMode)
            st.copy(
                queueState = next,
                isPlaying = if (removedCurrent) false else st.isPlaying,
                positionMs = if (removedCurrent) 0L else st.positionMs,
                durationMs = if (removedCurrent) next.currentTrack?.durationMs ?: 0L else st.durationMs,
            )
        }
    }
    fun clearUserQueue() {
        val clear: (PlaybackState) -> PlaybackState = { st ->
            st.copy(queueState = st.queueState.copy(userQueue = listOfNotNull(st.currentTrack),
                userQueueIndex = if (st.currentTrack == null) -1 else 0, history = emptyList()))
        }
        if (!PlaybackLink.edit(clear)) updateState(clear)
    }
    fun onTrackDeleted(path: String) {
        service?.onTrackDeleted(path) ?: updateState { st ->
            val (next, removedCurrent) = QueueLogic.removeByPath(st.queueState, path, st.repeatMode)
            st.copy(
                queueState = next,
                isPlaying = if (removedCurrent) false else st.isPlaying,
                positionMs = if (removedCurrent) 0L else st.positionMs,
                durationMs = if (removedCurrent) next.currentTrack?.durationMs ?: 0L else st.durationMs,
            )
        }
    }
    fun currentPositionMs(): Long = PlaybackLink.remote.value?.positionMs ?: service?.currentPositionMs() ?: _state.value.positionMs

    fun refreshTrackMetadata(updatedByPath: Map<String, Track>) {
        updateState { st ->
            val q = st.queueState
            st.copy(
                queueState = q.copy(
                    userQueue = q.userQueue.map { updatedByPath[it.path] ?: it },
                    contextTracks = q.contextTracks.map { updatedByPath[it.path] ?: it },
                    originalContextTracks = q.originalContextTracks.map { updatedByPath[it.path] ?: it },
                ),
            )
        }
    }
}

class PlaybackService : Service() {
    companion object {
        private const val CHANNEL_ID = "kompakt_music_playback"
        private const val NOTIFICATION_ID = 1001
        private const val SAVE_INTERVAL_MS = 3000L
        private val SPEEDS = listOf(1.0f, 1.25f, 1.5f, 1.75f, 2.0f)
    }

    private lateinit var stateStore: TrackStateStore
    private lateinit var audioManager: AudioManager
    private lateinit var mediaSession: MediaSessionCompat
    private var clock = PlaybackClock()
    private var mediaPlayer: MediaPlayer? = null
    private var preparing: MediaPlayer? = null
    private var source: SharedAudio.Source? = null
    private var focusRequest: AudioFocusRequest? = null
    private val handler = Handler(Looper.getMainLooper())
    private var noisyRegistered = false

    private val noisyReceiver = object : BroadcastReceiver() {
        override fun onReceive(context: Context?, intent: Intent?) {
            if (intent?.action == AudioManager.ACTION_AUDIO_BECOMING_NOISY) {
                pausePlayback()
            }
        }
    }

    private val focusListener = AudioManager.OnAudioFocusChangeListener { change ->
        when (change) {
            AudioManager.AUDIOFOCUS_LOSS,
            AudioManager.AUDIOFOCUS_LOSS_TRANSIENT -> pausePlayback()
        }
    }

    private fun isNearEnd(posMs: Long, durationMs: Long): Boolean =
        durationMs > 10_000L && posMs >= durationMs - 5_000L

    private val positionSaver = object : Runnable {
        override fun run() {
            val mp = mediaPlayer
            val track = PlaybackController.state.value.currentTrack
            if (mp != null && track != null && mp.isPlaying) {
                val pos = currentPositionMs()
                val dur = mp.duration.toLong().takeIf { it > 0L } ?: track.durationMs
                val clearListened = if (!isNearEnd(pos, dur)) false else null
                if (track.supportsResume) {
                    stateStore.savePosition(track.path, pos, markListened = clearListened)
                }
                PlaybackController.updateState { it.copy(positionMs = pos) }
                handler.postDelayed(this, SAVE_INTERVAL_MS)
            }
        }
    }

    override fun onCreate() {
        super.onCreate()
        stateStore = TrackStateStore(this)
        audioManager = getSystemService(Context.AUDIO_SERVICE) as AudioManager
        createChannel()

        mediaSession = MediaSessionCompat(this, "Lytt").apply {
            setCallback(object : MediaSessionCompat.Callback() {
                override fun onPlay() { resumePlayback() }
                override fun onPause() { pausePlayback() }
                override fun onSkipToNext() { skipNext() }
                override fun onSkipToPrevious() { skipPrevious() }
                override fun onSeekTo(pos: Long) { seekTo(pos) }
                override fun onFastForward() { seekBy(10_000L) }
                override fun onRewind() { seekBy(-10_000L) }
                override fun onStop() { pausePlayback() }
            })
            isActive = true
        }

        PlaybackController.service = this
        startForeground(NOTIFICATION_ID, buildNotification())
        PlaybackController.pendingStart?.let { action ->
            PlaybackController.pendingStart = null
            action()
        }
    }

    override fun onStartCommand(intent: Intent?, flags: Int, startId: Int): Int {
        if (intent != null) {
            MediaButtonReceiver.handleIntent(mediaSession, intent)
        }
        return START_STICKY
    }

    override fun onBind(intent: Intent?): IBinder? = null

    override fun onDestroy() {
        saveCurrentPosition()
        stopPositionSaver()
        unregisterNoisy()
        releasePlayer()
        abandonAudioFocus()
        mediaSession.isActive = false
        mediaSession.release()
        if (PlaybackController.service === this) {
            PlaybackController.service = null
        }
        super.onDestroy()
    }

    fun playContext(contextName: String, tracks: List<Track>, startIndex: Int, handoff: Long? = null) {
        val tapped = tracks.getOrNull(startIndex) ?: return
        val current = PlaybackController.state.value
        if (handoff == null && current.currentTrack?.path == tapped.path && mediaPlayer != null) {
            // Already loaded: preserve current queue/shuffle in same context, or swap surrounding context cleanly.
            if (current.queueState.contextName != contextName) {
                PlaybackController.updateState { st ->
                    val (ctxTracks, ctxIdx, origCtx) = if (st.shuffle && tracks.size > 1) {
                        val others = tracks.filterIndexed { i, _ -> i != startIndex }
                        Triple(listOf(tapped) + others.shuffled(), 0, tracks)
                    } else {
                        Triple(tracks, startIndex, emptyList())
                    }
                    st.copy(
                        queueState = st.queueState.copy(
                            contextName = contextName,
                            contextTracks = ctxTracks,
                            contextIndex = ctxIdx,
                            originalContextTracks = origCtx,
                        )
                    )
                }
            }
            if (!current.isPlaying) {
                if (!tapped.supportsResume) {
                    seekTo(0L)
                }
                resumePlayback()
            }
            return
        }
        saveCurrentPosition()
        val latest = PlaybackController.state.value
        val next = QueueLogic.startContext(
            latest.queueState,
            contextName,
            tracks,
            startIndex,
            shuffle = latest.shuffle,
        )
        PlaybackController.updateState { it.copy(queueState = next) }
        next.currentTrack?.let { loadAndStart(it, resumeSaved = true, handoff = handoff) }
    }

    fun playNextTrack(track: Track) {
        val (next, startedImmediately) = QueueLogic.playNext(
            PlaybackController.state.value.queueState,
            track,
        )
        PlaybackController.updateState { it.copy(queueState = next) }
        if (startedImmediately) {
            loadAndStart(track, resumeSaved = true)
        }
    }

    fun enqueueTrack(track: Track) {
        val (next, startedImmediately) = QueueLogic.enqueue(
            PlaybackController.state.value.queueState,
            track,
        )
        PlaybackController.updateState { it.copy(queueState = next) }
        if (startedImmediately) {
            loadAndStart(track, resumeSaved = true)
        }
    }

    fun jumpToUserQueue(index: Int) {
        val st = PlaybackController.state.value
        if (index !in st.queueState.userQueue.indices) return
        if (index == st.queueState.userQueueIndex) {
            if (!st.isPlaying) {
                resumePlayback()
            }
            return
        }
        saveCurrentPosition()
        val next = QueueLogic.jumpToUserQueue(PlaybackController.state.value.queueState, index) ?: return
        PlaybackController.updateState { it.copy(queueState = next) }
        next.currentTrack?.let { loadAndStart(it, resumeSaved = true) }
    }

    fun jumpToUpcomingContext(offset: Int) {
        saveCurrentPosition()
        val next = QueueLogic.jumpToUpcomingContext(PlaybackController.state.value.queueState, offset) ?: return
        PlaybackController.updateState { it.copy(queueState = next) }
        next.currentTrack?.let { loadAndStart(it, resumeSaved = true) }
    }

    fun removeUserQueueItem(index: Int) {
        val st = PlaybackController.state.value
        val hadNext = index < st.queueState.userQueue.lastIndex || st.queueState.upcomingContext.isNotEmpty()
        val (nextQueue, removedCurrent) = QueueLogic.removeUserQueueItem(
            st.queueState,
            index,
            repeatMode = st.repeatMode,
        )
        if (!removedCurrent) {
            PlaybackController.updateState { it.copy(queueState = nextQueue) }
            return
        }
        val wasPlaying = st.isPlaying
        saveCurrentPosition()
        stopPositionSaver()
        unregisterNoisy()
        releasePlayer()
        applyAfterCurrentRemoved(
            nextQueue = nextQueue,
            shouldAutoPlay = wasPlaying && (hadNext || st.repeatMode == RepeatMode.ALL),
        )
    }

    fun releaseOutput() {
        saveCurrentPosition()
        stopPositionSaver()
        unregisterNoisy()
        releasePlayer()
        abandonAudioFocus()
        mediaSession.isActive = false
        stopForeground(STOP_FOREGROUND_REMOVE)
        stopSelf()
    }

    fun playShared(state: PlaybackState, position: Long?) {
        val track = state.currentTrack ?: return
        saveCurrentPosition()
        mediaSession.isActive = true
        PlaybackController.applyShared(state.copy(isPlaying = false))
        loadAndStart(track, resumeSaved = position == null, handoff = position)
    }

    private fun applyAfterCurrentRemoved(nextQueue: PlaybackQueueState, shouldAutoPlay: Boolean) {
        val nextTrack = nextQueue.currentTrack
        if (nextTrack != null) {
            PlaybackController.updateState {
                it.copy(
                    queueState = nextQueue,
                    isPlaying = false,
                    positionMs = 0L,
                    durationMs = nextTrack.durationMs,
                )
            }
            if (shouldAutoPlay) {
                loadAndStart(nextTrack, resumeSaved = true)
            } else {
                updateSessionMetadata(nextTrack, nextTrack.durationMs)
                updateSessionState()
                updateNotification()
            }
        } else {
            PlaybackController.updateState {
                it.copy(
                    queueState = nextQueue,
                    isPlaying = false,
                    positionMs = 0L,
                    durationMs = 0L,
                )
            }
            updateSessionState()
            updateNotification()
        }
    }

    fun togglePlayPause() {
        if (preparing != null) {
            releasePlayer()
            PlaybackController.updateState { it.copy(isPlaying = false) }
            return
        }
        val mp = mediaPlayer
        if (mp != null && mp.isPlaying) pausePlayback() else resumePlayback()
    }

    fun skipNext() {
        saveCurrentPosition()
        val st = PlaybackController.state.value
        val next = QueueLogic.advance(
            st.queueState,
            repeatMode = st.repeatMode,
            shuffle = st.shuffle,
            fromCompletion = false,
        )
        val nextTrack = next?.currentTrack
        if (next != null && nextTrack != null) {
            PlaybackController.updateState { it.copy(queueState = next) }
            loadAndStart(nextTrack, resumeSaved = true)
        } else {
            pausePlayback()
        }
    }

    fun onTrackDeleted(path: String) {
        val st = PlaybackController.state.value
        val curIdx = st.queueState.userQueueIndex
        val hasFollowingOther =
            (curIdx >= 0 && st.queueState.userQueue.drop(curIdx + 1).any { it.path != path }) ||
                st.queueState.upcomingContext.any { it.path != path }
        val (nextQueue, removedCurrent) = QueueLogic.removeByPath(
            st.queueState,
            path,
            repeatMode = st.repeatMode,
        )
        if (!removedCurrent) {
            PlaybackController.updateState { it.copy(queueState = nextQueue) }
            return
        }
        val wasPlaying = st.isPlaying
        stopPositionSaver()
        unregisterNoisy()
        releasePlayer()
        applyAfterCurrentRemoved(
            nextQueue = nextQueue,
            shouldAutoPlay = wasPlaying && (hasFollowingOther || st.repeatMode == RepeatMode.ALL),
        )
    }

    fun skipPrevious() {
        val mp = mediaPlayer
        if (mp != null && currentPositionMs() > 3000) {
            seekTo(0L)
            return
        }
        saveCurrentPosition()
        val st = PlaybackController.state.value
        val prev = QueueLogic.stepBack(st.queueState, st.repeatMode) ?: return
        PlaybackController.updateState { it.copy(queueState = prev) }
        prev.currentTrack?.let { loadAndStart(it, resumeSaved = true) }
    }

    fun seekBy(deltaMs: Long) {
        val mp = mediaPlayer ?: return
        val duration = mp.duration.toLong().coerceAtLeast(0L)
        val target = (currentPositionMs() + deltaMs).coerceIn(0L, duration)
        seekTo(target)
    }

    fun seekTo(posMs: Long) {
        val mp = mediaPlayer ?: return
        val dur = mp.duration.toLong().coerceAtLeast(0L)
        val clamped = posMs.coerceIn(0L, dur)
        clock.seek(clamped, android.os.SystemClock.elapsedRealtime())
        mp.seekTo(clamped.toInt())
        val track = PlaybackController.state.value.currentTrack
        val clearListened = if (!isNearEnd(clamped, dur)) false else null
        if (track != null && track.supportsResume) {
            stateStore.savePosition(track.path, clamped, markListened = clearListened)
        }
        PlaybackController.updateState { cur ->
            val q = cur.queueState
            val mark: (Track) -> Track = {
                if (track != null && it.path == track.path) {
                    it.copy(
                        positionMs = clamped,
                        isListened = clearListened ?: it.isListened,
                    )
                } else it
            }
            cur.copy(
                positionMs = clamped,
                queueState = q.copy(
                    userQueue = q.userQueue.map(mark),
                    contextTracks = q.contextTracks.map(mark),
                    originalContextTracks = q.originalContextTracks.map(mark),
                ),
                stateVersion = cur.stateVersion + 1,
            )
        }
        updateSessionState()
    }

    fun restartTrack() {
        seekTo(0L)
        if (mediaPlayer?.isPlaying == false) {
            resumePlayback()
        }
    }

    fun cycleRepeatMode() {
        PlaybackController.updateState { it.copy(repeatMode = it.repeatMode.next()) }
    }

    fun toggleShuffle() {
        PlaybackController.updateState { st ->
            val nextShuffle = !st.shuffle
            st.copy(
                shuffle = nextShuffle,
                queueState = QueueLogic.setShuffle(st.queueState, nextShuffle),
            )
        }
    }

    fun cycleSpeed() {
        val current = PlaybackController.state.value.speed
        val idx = SPEEDS.indexOfFirst { kotlin.math.abs(it - current) < 0.05f }
        val next = SPEEDS[(idx + 1) % SPEEDS.size]
        PlaybackController.updateState { it.copy(speed = next) }
        applySpeed(next)
    }

    fun currentPositionMs(): Long = try {
        mediaPlayer?.let {
            clock.read(it.currentPosition.toLong(), android.os.SystemClock.elapsedRealtime())
        } ?: PlaybackController.state.value.positionMs
    } catch (_: Exception) {
        PlaybackController.state.value.positionMs
    }

    private fun applySpeed(speed: Float) {
        val mp = mediaPlayer ?: return
        try {
            val wasPlaying = mp.isPlaying
            mp.playbackParams = mp.playbackParams.setSpeed(speed)
            if (!wasPlaying) mp.pause()
        } catch (_: Exception) {
        }
    }

    private fun loadAndStart(track: Track, resumeSaved: Boolean, handoff: Long? = null) {
        releasePlayer()
        if (!requestAudioFocus()) return

        val savedPos = handoff ?: if (resumeSaved && track.supportsResume) stateStore.getState(track.path).positionMs else 0L
        val mp = MediaPlayer()
        preparing = mp
        PlaybackController.updateState { it.copy(isPlaying = false, positionMs = savedPos, durationMs = track.durationMs) }

        fun failed() {
            if (mp !== preparing && mp !== mediaPlayer) return
            val blocked = source?.blocked == true || (track.copyInfo != null && !java.io.File(track.path).isFile && !AudioPolicy.canStream(this))
            releasePlayer()
            stopPositionSaver()
            unregisterNoisy()
            abandonAudioFocus()
            PlaybackController.updateState { it.copy(isPlaying = false) }
            SharedAudio.notify(applicationContext, if (blocked)
                "Connect to Wi-Fi or turn on cellular streaming in Settings."
            else if (track.copyInfo != null)
                "Audio unavailable. Reconnect your computer or Heim and try again." else "Couldn’t play this file.")
            updateSessionState()
            updateNotification()
        }

        try {
            mp.setWakeMode(applicationContext, PowerManager.PARTIAL_WAKE_LOCK)
            mp.setAudioAttributes(AudioAttributes.Builder()
                .setUsage(AudioAttributes.USAGE_MEDIA)
                .setContentType(AudioAttributes.CONTENT_TYPE_MUSIC)
                .build())
            val copy = track.copyInfo
            if (copy != null && !java.io.File(track.path).isFile) {
                if (!AudioPolicy.canStream(this)) { failed(); return }
                val stream = SharedAudio.Source(applicationContext, copy, java.io.File(track.path))
                source = stream
                mp.setDataSource(stream)
            } else mp.setDataSource(track.path)
            mp.setOnErrorListener { _, _, _ -> failed(); true }
            mp.setOnCompletionListener { if (it === mediaPlayer) onTrackCompleted() }
            mp.setOnPreparedListener {
                if (it !== preparing) return@setOnPreparedListener
                preparing = null
                clock = PlaybackClock()
                mediaPlayer = mp
                try {
                    val duration = mp.duration.toLong().coerceAtLeast(0L)
                    val start = if (handoff != null) handoff.coerceIn(0L, (duration - 1).coerceAtLeast(0L))
                        else savedPos.takeIf { pos -> pos in 1000L until (duration - 3000L) } ?: 0L
                    if (start > 0L) {
                        clock.seek(start, android.os.SystemClock.elapsedRealtime())
                        mp.seekTo(start.toInt())
                    }
                    mp.start()
                    applySpeed(PlaybackController.state.value.speed)
                    registerNoisy()
                    PlaybackController.updateState { st ->
                        st.copy(isPlaying = true, positionMs = start, durationMs = duration.takeIf { it > 0L } ?: track.durationMs)
                    }
                    startPositionSaver()
                    updateSessionMetadata(track, duration)
                    updateSessionState()
                    updateNotification()
                } catch (_: Exception) { failed() }
            }
            mp.prepareAsync()
        } catch (_: Exception) { failed() }
    }

    private fun onTrackCompleted() {
        val st = PlaybackController.state.value
        val finished = st.currentTrack
        if (finished != null) {
            val autoListened = if (finished.isPodcast || finished.isAudiobook) true else null
            stateStore.savePosition(finished.path, 0L, markListened = autoListened)
            PlaybackController.updateState { cur ->
                val q = cur.queueState
                val mark: (Track) -> Track = {
                    if (it.path == finished.path) {
                        it.copy(positionMs = 0L, isListened = autoListened ?: it.isListened)
                    } else it
                }
                cur.copy(
                    queueState = q.copy(
                        userQueue = q.userQueue.map(mark),
                        contextTracks = q.contextTracks.map(mark),
                        originalContextTracks = q.originalContextTracks.map(mark),
                    ),
                    stateVersion = cur.stateVersion + 1,
                )
            }
        }
        val latest = PlaybackController.state.value
        val next = QueueLogic.advance(
            latest.queueState,
            repeatMode = latest.repeatMode,
            shuffle = latest.shuffle,
            fromCompletion = true,
        )
        val nextTrack = next?.currentTrack
        if (next != null && nextTrack != null) {
            PlaybackController.updateState { it.copy(queueState = next) }
            loadAndStart(nextTrack, resumeSaved = false)
        } else {
            stopPositionSaver()
            unregisterNoisy()
            PlaybackController.updateState { it.copy(isPlaying = false, positionMs = 0L) }
            updateSessionState()
            updateNotification()
        }
    }

    private fun pausePlayback() {
        if (preparing != null) releasePlayer()
        val mp = mediaPlayer ?: return
        if (mp.isPlaying) {
            mp.pause()
        }
        saveCurrentPosition()
        stopPositionSaver()
        unregisterNoisy()
        PlaybackController.updateState {
            it.copy(isPlaying = false, positionMs = currentPositionMs())
        }
        updateSessionState()
        updateNotification()
    }

    private fun resumePlayback() {
        val mp = mediaPlayer
        if (mp == null) {
            PlaybackController.state.value.currentTrack?.let { loadAndStart(it, resumeSaved = true) }
            return
        }
        if (!requestAudioFocus()) return
        mp.start()
        registerNoisy()
        PlaybackController.updateState { it.copy(isPlaying = true) }
        startPositionSaver()
        updateSessionState()
        updateNotification()
    }

    private fun saveCurrentPosition() {
        val mp = mediaPlayer ?: return
        val track = PlaybackController.state.value.currentTrack ?: return
        if (!track.supportsResume) return
        val pos = currentPositionMs()
        val dur = try { mp.duration.toLong().takeIf { it > 0L } ?: track.durationMs } catch (_: Exception) { track.durationMs }
        val clearListened = if (!isNearEnd(pos, dur)) false else null
        stateStore.savePosition(track.path, pos, markListened = clearListened)
        PlaybackController.updateState { cur ->
            val q = cur.queueState
            val mark: (Track) -> Track = {
                if (it.path == track.path) {
                    it.copy(
                        positionMs = pos,
                        isListened = clearListened ?: it.isListened,
                    )
                } else it
            }
            cur.copy(
                positionMs = pos,
                queueState = q.copy(
                    userQueue = q.userQueue.map(mark),
                    contextTracks = q.contextTracks.map(mark),
                    originalContextTracks = q.originalContextTracks.map(mark),
                ),
                stateVersion = cur.stateVersion + 1,
            )
        }
    }

    private fun startPositionSaver() {
        handler.removeCallbacks(positionSaver)
        handler.postDelayed(positionSaver, SAVE_INTERVAL_MS)
    }

    private fun stopPositionSaver() {
        handler.removeCallbacks(positionSaver)
    }

    private fun requestAudioFocus(): Boolean {
        val req = AudioFocusRequest.Builder(AudioManager.AUDIOFOCUS_GAIN)
            .setAudioAttributes(
                AudioAttributes.Builder()
                    .setUsage(AudioAttributes.USAGE_MEDIA)
                    .setContentType(AudioAttributes.CONTENT_TYPE_MUSIC)
                    .build()
            )
            .setOnAudioFocusChangeListener(focusListener)
            .build()
        focusRequest = req
        return audioManager.requestAudioFocus(req) == AudioManager.AUDIOFOCUS_REQUEST_GRANTED
    }

    private fun abandonAudioFocus() {
        focusRequest?.let { audioManager.abandonAudioFocusRequest(it) }
        focusRequest = null
    }

    private fun registerNoisy() {
        if (!noisyRegistered) {
            registerReceiver(noisyReceiver, IntentFilter(AudioManager.ACTION_AUDIO_BECOMING_NOISY))
            noisyRegistered = true
        }
    }

    private fun unregisterNoisy() {
        if (noisyRegistered) {
            try { unregisterReceiver(noisyReceiver) } catch (_: Exception) {}
            noisyRegistered = false
        }
    }

    private fun releasePlayer() {
        val loading = preparing
        preparing = null
        loading?.let { it.setOnPreparedListener(null); it.setOnErrorListener(null); it.release() }
        source?.close()
        source = null
        mediaPlayer?.let { mp ->
            try {
                if (mp.isPlaying) mp.stop()
            } catch (_: Exception) {}
            try {
                mp.release()
            } catch (_: Exception) {}
        }
        mediaPlayer = null
    }

    private fun updateSessionMetadata(track: Track, durationMs: Long) {
        mediaSession.setMetadata(
            MediaMetadataCompat.Builder()
                .putString(MediaMetadataCompat.METADATA_KEY_TITLE, track.title)
                .putString(MediaMetadataCompat.METADATA_KEY_ARTIST, track.artist)
                .putString(MediaMetadataCompat.METADATA_KEY_ALBUM, track.album)
                .putLong(MediaMetadataCompat.METADATA_KEY_DURATION, durationMs)
                .build()
        )
    }

    private fun updateSessionState() {
        val st = PlaybackController.state.value
        val stateCode = if (st.isPlaying) {
            PlaybackStateCompat.STATE_PLAYING
        } else {
            PlaybackStateCompat.STATE_PAUSED
        }
        mediaSession.setPlaybackState(
            PlaybackStateCompat.Builder()
                .setActions(
                    PlaybackStateCompat.ACTION_PLAY or
                        PlaybackStateCompat.ACTION_PAUSE or
                        PlaybackStateCompat.ACTION_PLAY_PAUSE or
                        PlaybackStateCompat.ACTION_SKIP_TO_NEXT or
                        PlaybackStateCompat.ACTION_SKIP_TO_PREVIOUS or
                        PlaybackStateCompat.ACTION_SEEK_TO or
                        PlaybackStateCompat.ACTION_FAST_FORWARD or
                        PlaybackStateCompat.ACTION_REWIND
                )
                .setState(stateCode, st.positionMs, if (st.isPlaying) st.speed else 0f)
                .build()
        )
    }

    private fun createChannel() {
        val nm = getSystemService(Context.NOTIFICATION_SERVICE) as NotificationManager
        val channel = NotificationChannel(
            CHANNEL_ID,
            "Music playback",
            NotificationManager.IMPORTANCE_LOW
        ).apply {
            setShowBadge(false)
            setSound(null, null)
            enableVibration(false)
        }
        nm.createNotificationChannel(channel)
    }

    private fun buildNotification(): Notification {
        val st = PlaybackController.state.value
        val track = st.currentTrack
        val openIntent = PendingIntent.getActivity(
            this,
            0,
            Intent(this, MainActivity::class.java),
            PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT
        )
        return NotificationCompat.Builder(this, CHANNEL_ID)
            .setSmallIcon(R.drawable.ic_stat_music)
            .setContentTitle(track?.title ?: "Lytt")
            .setContentText(track?.artist ?: "Ready")
            .setContentIntent(openIntent)
            .setOngoing(st.isPlaying)
            .setSilent(true)
            .setStyle(MediaStyle().setMediaSession(mediaSession.sessionToken))
            .build()
    }

    private fun updateNotification() {
        val nm = getSystemService(Context.NOTIFICATION_SERVICE) as NotificationManager
        nm.notify(NOTIFICATION_ID, buildNotification())
    }
}
