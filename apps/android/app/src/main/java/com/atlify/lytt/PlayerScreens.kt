package com.atlify.lytt

import androidx.compose.material.icons.filled.Favorite
import androidx.compose.material.icons.filled.FavoriteBorder
import androidx.activity.compose.BackHandler
import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.ExperimentalFoundationApi
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.combinedClickable
import androidx.compose.foundation.gestures.awaitEachGesture
import androidx.compose.foundation.gestures.awaitFirstDown
import androidx.compose.foundation.gestures.waitForUpOrCancellation
import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.runtime.collectAsState
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.itemsIndexed
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.filled.PlaylistAdd
import androidx.compose.material.icons.automirrored.filled.QueueMusic
import androidx.compose.material.icons.filled.Check
import androidx.compose.material.icons.filled.CheckCircle
import androidx.compose.material.icons.filled.Close
import androidx.compose.material.icons.filled.Delete
import androidx.compose.material.icons.filled.DeleteSweep
import androidx.compose.material.icons.filled.Edit
import androidx.compose.material.icons.filled.Forward10
import androidx.compose.material.icons.filled.KeyboardArrowDown
import androidx.compose.material.icons.filled.KeyboardArrowUp
import androidx.compose.material.icons.filled.Pause
import androidx.compose.material.icons.filled.PlayArrow
import androidx.compose.material.icons.filled.RadioButtonUnchecked
import androidx.compose.material.icons.filled.Repeat
import androidx.compose.material.icons.filled.RepeatOne
import androidx.compose.material.icons.filled.Replay10
import androidx.compose.material.icons.filled.Shuffle
import androidx.compose.material.icons.filled.SkipNext
import androidx.compose.material.icons.filled.SkipPrevious
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import com.atlify.eink.ui.LocalEinkPalette
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.compose.material.icons.filled.FastForward
import androidx.compose.material.icons.filled.FastRewind
import androidx.compose.ui.semantics.onClick
import androidx.compose.ui.semantics.semantics
import com.mudita.mmd.components.text.TextMMD
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch

@Composable
fun MiniPlayerBar(
    track: Track,
    isPlaying: Boolean,
    positionMs: Long,
    durationMs: Long,
    queueCount: Int,
    onOpen: () -> Unit,
    onOpenQueue: () -> Unit,
    onTogglePlay: () -> Unit,
) {
    val remote by PlaybackLink.remote.collectAsState()
    val resumed = LocalResumed.current
    var tick by remember { mutableIntStateOf(0) }
    LaunchedEffect(resumed, isPlaying, track.path) {
        if (!resumed || !isPlaying) return@LaunchedEffect
        while (true) {
            delay(2000L)
            tick++
        }
    }
    val livePos = remember(positionMs, tick, resumed, track.path, isPlaying, remote != null) {
        if (isPlaying) PlaybackController.currentPositionMs() else positionMs
    }
    val duration = durationMs.takeIf { it > 0L } ?: track.durationMs
    val progress = if (duration > 0L) (livePos.toFloat() / duration.toFloat()).coerceIn(0f, 1f) else 0f

    Box(
        modifier = Modifier
            .fillMaxWidth()
            .height(64.dp)
            .background(LocalEinkPalette.current.canvas)
            .clickable(
                interactionSource = remember { MutableInteractionSource() },
                indication = null,
                onClick = onOpen,
            ),
    ) {
        Row(
            modifier = Modifier
                .fillMaxSize()
                .padding(start = Gutter, end = 4.dp, bottom = 4.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Column(Modifier.weight(1f)) {
                TextMMD(
                    track.title,
                    style = MaterialTheme.typography.titleSmall,
                    fontWeight = FontWeight.Bold,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                )
                TextMMD(
                    outputLabel(track, remote, isPlaying, short = true),
                    style = MaterialTheme.typography.labelSmall,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                )
            }
            IconButton(onClick = onOpenQueue) {
                Box(contentAlignment = Alignment.Center) {
                    Icon(
                        imageVector = Icons.AutoMirrored.Filled.QueueMusic,
                        contentDescription = if (queueCount > 0) "Queue ($queueCount)" else "Queue",
                        modifier = Modifier.size(26.dp),
                        tint = LocalEinkPalette.current.ink,
                    )
                }
            }
            IconButton(onClick = onTogglePlay) {
                Icon(
                    imageVector = if (isPlaying) Icons.Filled.Pause else Icons.Filled.PlayArrow,
                    contentDescription = if (isPlaying) "Pause" else "Play",
                    modifier = Modifier.size(32.dp),
                    tint = LocalEinkPalette.current.ink,
                )
            }
        }
        PlaybackRail(track, remote, progress, Modifier.align(Alignment.BottomStart))
    }
}

@Composable
fun NowPlayingScreen(
    playback: PlaybackState,
    onRemoveDownload: (Track) -> Unit,
    onBack: () -> Unit,
    onOpenQueue: () -> Unit,
    onToggleListened: (Track) -> Unit,
    onAddToPlaylist: (Track) -> Unit,
    onDelete: (Track) -> Unit,
) {
    val track = playback.currentTrack ?: return
    val remote by PlaybackLink.remote.collectAsState()
    val transferring by PlaybackLink.transferring.collectAsState()
    val likes by PlaybackLink.likes.collectAsState()
    val resumed = LocalResumed.current
    var tick by remember { mutableIntStateOf(0) }
    // Only tick while visible in the foreground and actively playing.
    LaunchedEffect(resumed, playback.isPlaying, track.path) {
        if (!resumed || !playback.isPlaying) return@LaunchedEffect
        while (true) {
            delay(1000L)
            tick++
        }
    }
    val livePos = remember(playback.positionMs, tick, resumed, track.path, playback.isPlaying, remote != null) {
        if (playback.isPlaying) PlaybackController.currentPositionMs() else playback.positionMs
    }
    val duration = playback.durationMs.takeIf { it > 0L } ?: track.durationMs.coerceAtLeast(1L)
    val speedLabel = when (playback.speed) {
        1.0f -> "1x"
        1.25f -> "1.25x"
        1.5f -> "1.5x"
        1.75f -> "1.75x"
        2.0f -> "2x"
        else -> "${playback.speed}x"
    }

    Column(
        modifier = Modifier
            .fillMaxSize()
            .background(LocalEinkPalette.current.canvas),
    ) {
        AppBar(
            title = when {
                track.isPodcast -> track.showName
                track.isAudiobook -> track.bookTitle
                else -> "Now Playing"
            },
            onBack = onBack,
            actions = {
                PlaybackLink.key(track).let { key ->
                    val liked = key in likes
                    IconButton(onClick = { PlaybackLink.like(track) }) {
                        Icon(if (liked) Icons.Filled.Favorite else Icons.Filled.FavoriteBorder,
                            if (liked) "Remove from Liked" else "Like", tint = LocalEinkPalette.current.ink)
                    }
                }
                if (track.copyInfo == null && remote == null) IconButton(onClick = { onDelete(track) }) {
                    Icon(Icons.Filled.Delete, "Delete", tint = LocalEinkPalette.current.ink)
                }
                IconButton(onClick = onOpenQueue) {
                    Icon(Icons.AutoMirrored.Filled.QueueMusic, "Queue", tint = LocalEinkPalette.current.ink)
                }
            },
        )

        PlayerBody { compact ->
            // Track identity
            Column(verticalArrangement = Arrangement.spacedBy(if (compact) 3.dp else 8.dp)) {
                TextMMD(
                    track.title,
                    fontSize = if (compact) 23.sp else 26.sp,
                    fontWeight = FontWeight.Bold,
                    maxLines = if (compact) 2 else 3,
                    overflow = TextOverflow.Ellipsis,
                )
                TextMMD(
                    if (track.isPodcast) track.showName else track.artist,
                    style = MaterialTheme.typography.titleMedium,
                    maxLines = if (compact) 1 else 2,
                    overflow = TextOverflow.Ellipsis,
                )
                TextMMD(
                    outputLabel(track, remote, playback.isPlaying, short = false),
                    style = MaterialTheme.typography.bodySmall,
                    maxLines = 1, overflow = TextOverflow.Ellipsis,
                )
                if (!compact && track.isMusic && track.album.isNotBlank()) {
                    TextMMD(track.album, style = MaterialTheme.typography.bodySmall, maxLines = 1)
                }
            }

            // Scrubber + fixed-width timer digits
            Column {
                PlaybackRail(track, remote, livePos.toFloat() / duration) {
                    PlaybackController.seekTo((it * duration).toLong())
                }
                Row(
                    modifier = Modifier.fillMaxWidth(),
                    horizontalArrangement = Arrangement.SpaceBetween,
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    FixedDigits(LibraryLogic.formatDuration(livePos), 15.sp)
                    FixedDigits(LibraryLogic.formatDuration(duration), 15.sp)
                }

                Spacer(Modifier.height(if (compact) 8.dp else 28.dp))

                // Keep all seven touch targets at least 48 dp. Use two rows on narrower screens.
                BoxWithConstraints(Modifier.fillMaxWidth()) {
                    val wide = maxWidth >= 344.dp
                    @Composable fun scan(forward: Boolean) {
                        val sign = if (forward) 1L else -1L
                        HoldSeekButton(
                            icon = if (forward) Icons.Filled.FastForward else Icons.Filled.FastRewind,
                            contentDescription = if (forward) "Fast forward 30 seconds" else "Rewind 30 seconds",
                            tapDeltaMs = sign * 30_000L, holdStepMs = sign * 10_000L,
                        )
                    }
                    Column {
                        Row(
                            modifier = Modifier.fillMaxWidth(),
                            horizontalArrangement = Arrangement.SpaceEvenly,
                            verticalAlignment = Alignment.CenterVertically,
                        ) {
                            IconButton(onClick = { PlaybackController.previous() }, modifier = Modifier.size(48.dp)) {
                                Icon(Icons.Filled.SkipPrevious, "Previous", Modifier.size(34.dp), tint = LocalEinkPalette.current.ink)
                            }
                            if (wide) scan(false)
                            HoldSeekButton(
                                icon = Icons.Filled.Replay10,
                                contentDescription = "Rewind 10s or hold to scrub",
                                tapDeltaMs = -10_000L,
                                holdStepMs = -5_000L,
                            )

                            Box(
                                modifier = Modifier
                                    .size(if (wide) 56.dp else 60.dp)
                                    .background(LocalEinkPalette.current.ink, CircleShape)
                                    .clickable(
                                        interactionSource = remember { MutableInteractionSource() },
                                        indication = null,
                                        onClick = { PlaybackController.togglePlayPause() },
                                    ),
                                contentAlignment = Alignment.Center,
                            ) {
                                Icon(
                                    imageVector = if (playback.isPlaying) Icons.Filled.Pause else Icons.Filled.PlayArrow,
                                    contentDescription = if (playback.isPlaying) "Pause" else "Play",
                                    modifier = Modifier.size(38.dp),
                                    tint = LocalEinkPalette.current.canvas,
                                )
                            }

                            HoldSeekButton(
                                icon = Icons.Filled.Forward10,
                                contentDescription = "Forward 10s or hold to scrub",
                                tapDeltaMs = 10_000L,
                                holdStepMs = 5_000L,
                            )
                            if (wide) scan(true)
                            IconButton(onClick = { PlaybackController.next() }, modifier = Modifier.size(48.dp)) {
                                Icon(Icons.Filled.SkipNext, "Next", Modifier.size(34.dp), tint = LocalEinkPalette.current.ink)
                            }
                        }

                        if (!wide) Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.SpaceEvenly) {
                            scan(false)
                            scan(true)
                        }
                    }
                }
                Spacer(Modifier.height(if (compact) 8.dp else 28.dp))

                // Uniform 56x48dp secondary tiles — zero layout shift when cycling speed or toggling states.
                Row(
                    modifier = Modifier.fillMaxWidth(),
                    horizontalArrangement = Arrangement.SpaceBetween,
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    IconToggleButton(
                        icon = if (playback.repeatMode == RepeatMode.ONE) Icons.Filled.RepeatOne else Icons.Filled.Repeat,
                        contentDescription = "Repeat",
                        active = playback.repeatMode != RepeatMode.OFF,
                        onClick = { PlaybackController.cycleRepeatMode() },
                    )
                    IconToggleButton(
                        icon = Icons.Filled.Shuffle,
                        contentDescription = "Shuffle",
                        active = playback.shuffle,
                        onClick = { PlaybackController.toggleShuffle() },
                    )
                    if (remote != null) {
                        SecondaryButton(if (transferring) "Moving…" else "Play here", enabled = !transferring) {
                            PlaybackLink.send("take")
                        }
                    } else Box(
                        modifier = Modifier
                            .width(ActionTileWidth)
                            .height(ActionTileHeight)
                            .background(if (playback.speed != 1.0f) LocalEinkPalette.current.ink else LocalEinkPalette.current.canvas, RoundedCornerShape(8.dp))
                            .border(BorderStroke(1.5.dp, LocalEinkPalette.current.ink), RoundedCornerShape(8.dp))
                            .clickable(
                                interactionSource = remember { MutableInteractionSource() },
                                indication = null,
                                onClick = { PlaybackController.cycleSpeed() },
                            ),
                        contentAlignment = Alignment.Center,
                    ) {
                        TextMMD(
                            text = speedLabel,
                            fontSize = 14.sp,
                            fontWeight = FontWeight.Bold,
                            color = if (playback.speed != 1.0f) LocalEinkPalette.current.canvas else LocalEinkPalette.current.ink,
                            maxLines = 1,
                            softWrap = false,
                        )
                    }
                    if (track.supportsResume) {
                        IconToggleButton(
                            icon = if (track.isListened) Icons.Filled.CheckCircle else Icons.Filled.RadioButtonUnchecked,
                            contentDescription = if (track.isListened) "Listened" else "Mark listened",
                            active = track.isListened,
                            onClick = { onToggleListened(track) },
                        )
                    }
                    IconToggleButton(
                        icon = Icons.AutoMirrored.Filled.PlaylistAdd,
                        contentDescription = "Save to playlist",
                        active = false,
                        onClick = { onAddToPlaylist(track) },
                    )
                }
                if (track.copyInfo != null) {
                    Spacer(Modifier.height(if (compact) 8.dp else 12.dp))
                    OfflineButton(track, inPlayer = true, onRemove = { onRemoveDownload(track) })
                }
            }
        }
    }
}

/** Keep the last action reachable on short displays and at larger text sizes. */
@Composable
private fun ColumnScope.PlayerBody(content: @Composable ColumnScope.(Boolean) -> Unit) {
    BoxWithConstraints(Modifier.weight(1f).fillMaxWidth()) {
        val viewport = maxHeight
        val compact = viewport < 480.dp
        Column(
            modifier = Modifier
                .fillMaxWidth()
                .verticalScroll(rememberScrollState())
                .heightIn(min = viewport)
                .padding(horizontal = if (maxWidth < 390.dp) 12.dp else 24.dp,
                    vertical = if (compact) 10.dp else 24.dp),
            verticalArrangement = Arrangement.SpaceBetween,
        ) { content(compact) }
    }
}

/** Tap to jump ±10s; press and hold to continuously rewind / fast-forward until release. */
@Composable
private fun HoldSeekButton(
    icon: ImageVector,
    contentDescription: String,
    tapDeltaMs: Long,
    holdStepMs: Long,
) {
    val context = LocalContext.current
    val scope = rememberCoroutineScope()
    Box(
        modifier = Modifier
            .size(48.dp)
            .semantics { onClick { PlaybackController.seekBy(tapDeltaMs); true } }
            .pointerInput(tapDeltaMs, holdStepMs) {
                awaitEachGesture {
                    awaitFirstDown(requireUnconsumed = false)
                    var held = false
                    val job = scope.launch {
                        delay(350L)
                        held = true
                        hapticBuzz(context, 65L)
                        while (true) {
                            PlaybackController.seekBy(holdStepMs)
                            delay(250L)
                        }
                    }
                    val released = try { waitForUpOrCancellation() != null } finally { job.cancel() }
                    if (released && !held) {
                        PlaybackController.seekBy(tapDeltaMs)
                    }
                }
            },
        contentAlignment = Alignment.Center,
    ) {
        Icon(icon, contentDescription, Modifier.size(36.dp), tint = LocalEinkPalette.current.ink)
    }
}

@Composable
fun QueueScreen(
    playback: PlaybackState,
    onBack: () -> Unit,
    onSelectQueue: (Int) -> Unit,
    onSelectUpcoming: (Int) -> Unit,
    onQueueTrackActions: (Int, Track) -> Unit,
    onUpcomingTrackActions: (Track) -> Unit,
    onSaveQueue: () -> Unit,
    onRequestClearQueue: () -> Unit,
) {
    val userQueue = playback.userQueue
    val userQueueIndex = playback.userQueueIndex
    val upcoming = playback.upcomingContext
    var editing by remember { mutableStateOf(false) }
    if (userQueue.isEmpty()) editing = false
    BackHandler(editing) { editing = false }
    val listState = rememberLazyListState(
        initialFirstVisibleItemIndex = if (userQueueIndex < 4) 0 else userQueueIndex.coerceAtMost(userQueue.size),
    )

    Column(Modifier.fillMaxSize().background(LocalEinkPalette.current.canvas)) {
        AppBar(if (editing) "Edit queue" else "Queue", onBack = if (editing) null else onBack) {
            if (editing) {
                IconButton(
                    onClick = {
                        if (userQueue.size > 1) onRequestClearQueue()
                        else PlaybackController.clearUserQueue()
                    },
                ) {
                    Icon(Icons.Filled.DeleteSweep, "Clear queue", tint = LocalEinkPalette.current.ink)
                }
                IconButton(onClick = { editing = false }) {
                    Icon(Icons.Filled.Check, "Done", tint = LocalEinkPalette.current.ink)
                }
            } else if (userQueue.isNotEmpty()) {
                IconButton(onClick = onSaveQueue) {
                    Icon(Icons.AutoMirrored.Filled.PlaylistAdd, "Save queue", tint = LocalEinkPalette.current.ink)
                }
                IconButton(onClick = { editing = true }) {
                    Icon(Icons.Filled.Edit, "Edit queue", tint = LocalEinkPalette.current.ink)
                }
            }
        }

        if (userQueue.isEmpty() && upcoming.isEmpty()) {
            EmptyNote("Nothing playing")
            return
        }

        ScrollList(Modifier.weight(1f), listState) {
            if (userQueue.isNotEmpty()) {
                val queueHeaderTitle = if (userQueueIndex in userQueue.indices) {
                    "Queue · ${userQueueIndex + 1} / ${userQueue.size}"
                } else {
                    "Queue (${userQueue.size})"
                }
                item(key = "hdr-queue") {
                    QueueHeaderBar(
                        title = queueHeaderTitle,
                        showControls = !editing,
                        repeatMode = playback.repeatMode,
                        shuffle = playback.shuffle,
                        onCycleRepeat = { PlaybackController.cycleRepeatMode() },
                        onToggleShuffle = { PlaybackController.toggleShuffle() },
                    )
                }
                itemsIndexed(userQueue, key = { idx, t -> "uq-${t.path}#$idx" }) { idx, track ->
                    val isCurrent = idx == userQueueIndex
                    if (editing) {
                        Row(
                            modifier = Modifier
                                .fillMaxWidth()
                                .height(RowHeight)
                                .padding(end = 4.dp),
                            verticalAlignment = Alignment.CenterVertically,
                        ) {
                            Box(
                                modifier = Modifier
                                    .width(4.dp)
                                    .fillMaxHeight()
                                    .background(if (isCurrent) LocalEinkPalette.current.ink else Color.Transparent),
                            )
                            Spacer(Modifier.width(12.dp))
                            Column(Modifier.weight(1f)) {
                                TextMMD(
                                    if (isCurrent) "▶ ${track.title}" else track.title,
                                    style = MaterialTheme.typography.titleMedium,
                                    fontWeight = if (isCurrent) FontWeight.Bold else FontWeight.Medium,
                                    maxLines = 1,
                                    overflow = TextOverflow.Ellipsis,
                                )
                                TextMMD(
                                    track.subtitleLabel,
                                    style = MaterialTheme.typography.bodySmall,
                                    maxLines = 1,
                                    overflow = TextOverflow.Ellipsis,
                                )
                            }
                            if (idx > 0) {
                                IconButton(onClick = { PlaybackController.moveUserQueueItem(idx, idx - 1) }) {
                                    Icon(Icons.Filled.KeyboardArrowUp, "Move up", tint = LocalEinkPalette.current.ink)
                                }
                            } else {
                                Spacer(Modifier.size(48.dp))
                            }
                            if (idx < userQueue.lastIndex) {
                                IconButton(onClick = { PlaybackController.moveUserQueueItem(idx, idx + 1) }) {
                                    Icon(Icons.Filled.KeyboardArrowDown, "Move down", tint = LocalEinkPalette.current.ink)
                                }
                            } else {
                                Spacer(Modifier.size(48.dp))
                            }
                            IconButton(onClick = { PlaybackController.removeUserQueueItem(idx) }) {
                                Icon(Icons.Filled.Close, "Remove", tint = LocalEinkPalette.current.ink)
                            }
                        }
                    } else {
                        QueueTrackRow(
                            track = track,
                            active = isCurrent,
                            onClick = { onSelectQueue(idx) },
                            onLongClick = { onQueueTrackActions(idx, track) },
                        )
                    }
                    DottedDivider()
                }
            }

            if (upcoming.isNotEmpty()) {
                val fromLabel = playback.contextName.ifBlank { "list" }
                item(key = "hdr-ctx") { QueueSectionHeader("Next from $fromLabel") }
                itemsIndexed(upcoming, key = { idx, t -> "ctx-${t.path}#$idx" }) { offset, track ->
                    QueueTrackRow(
                        track = track,
                        active = false,
                        onClick = { onSelectUpcoming(offset) },
                        onLongClick = { onUpcomingTrackActions(track) },
                    )
                    DottedDivider()
                }
            }
        }
    }
}

@Composable
private fun QueueHeaderBar(
    title: String,
    showControls: Boolean,
    repeatMode: RepeatMode,
    shuffle: Boolean,
    onCycleRepeat: () -> Unit,
    onToggleShuffle: () -> Unit,
) {
    Column(Modifier.fillMaxWidth().background(LocalEinkPalette.current.canvas)) {
        Row(
            modifier = Modifier
                .fillMaxWidth()
                .height(48.dp)
                .padding(start = Gutter, end = 6.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            TextMMD(
                title,
                modifier = Modifier.weight(1f),
                style = MaterialTheme.typography.labelMedium,
                fontWeight = FontWeight.Bold,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
            )
            if (showControls) {
                QueueMiniToggle(
                    icon = if (repeatMode == RepeatMode.ONE) Icons.Filled.RepeatOne else Icons.Filled.Repeat,
                    contentDescription = when (repeatMode) {
                        RepeatMode.OFF -> "Repeat off"
                        RepeatMode.ALL -> "Repeat all"
                        RepeatMode.ONE -> "Repeat one"
                    },
                    active = repeatMode != RepeatMode.OFF,
                    onClick = onCycleRepeat,
                )
                QueueMiniToggle(
                    icon = Icons.Filled.Shuffle,
                    contentDescription = if (shuffle) "Shuffle on" else "Shuffle off",
                    active = shuffle,
                    onClick = onToggleShuffle,
                )
            }
        }
        DottedDivider(inset = 0.dp)
    }
}

@Composable
private fun QueueMiniToggle(
    icon: ImageVector,
    contentDescription: String,
    active: Boolean,
    onClick: () -> Unit,
) {
    Box(
        modifier = Modifier
            .size(48.dp)
            .clickable(
                interactionSource = remember { MutableInteractionSource() },
                indication = null,
                onClick = onClick,
            ),
        contentAlignment = Alignment.Center,
    ) {
        Box(
            modifier = Modifier
                .width(38.dp)
                .height(32.dp)
                .background(if (active) LocalEinkPalette.current.ink else LocalEinkPalette.current.canvas, RoundedCornerShape(8.dp))
                .border(BorderStroke(1.5.dp, LocalEinkPalette.current.ink), RoundedCornerShape(8.dp)),
            contentAlignment = Alignment.Center,
        ) {
            Icon(
                imageVector = icon,
                contentDescription = contentDescription,
                tint = if (active) LocalEinkPalette.current.canvas else LocalEinkPalette.current.ink,
                modifier = Modifier.size(20.dp),
            )
        }
    }
}

@Composable
private fun QueueSectionHeader(title: String) {
    Column(Modifier.fillMaxWidth().background(LocalEinkPalette.current.canvas)) {
        TextMMD(
            title,
            modifier = Modifier.fillMaxWidth().padding(horizontal = Gutter, vertical = 10.dp),
            style = MaterialTheme.typography.labelMedium,
            fontWeight = FontWeight.Bold,
            maxLines = 1,
            overflow = TextOverflow.Ellipsis,
        )
        DottedDivider(inset = 0.dp)
    }
}

@OptIn(ExperimentalFoundationApi::class)
@Composable
private fun QueueTrackRow(
    track: Track,
    active: Boolean,
    onClick: () -> Unit,
    onLongClick: () -> Unit,
) {
    val context = LocalContext.current
    Row(
        modifier = Modifier
            .fillMaxWidth()
            .height(RowHeight)
            .combinedClickable(
                interactionSource = remember { MutableInteractionSource() },
                indication = null,
                onClick = onClick,
                onLongClick = {
                    hapticBuzz(context)
                    onLongClick()
                },
            )
            .padding(end = Gutter),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Box(
            modifier = Modifier
                .width(4.dp)
                .fillMaxHeight()
                .background(if (active) LocalEinkPalette.current.ink else Color.Transparent),
        )
        Spacer(Modifier.width(12.dp))
        Column(Modifier.weight(1f)) {
            TextMMD(
                if (active) "▶ ${track.title}" else track.title,
                style = MaterialTheme.typography.titleMedium,
                fontWeight = if (active) FontWeight.Bold else FontWeight.Medium,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
            )
            val sub = buildList {
                if (track.supportsResume && !track.publishedYearOnly) {
                    track.publishedAtSec?.let { add(LibraryLogic.formatUploadDate(it, yearOnly = false)) }
                }
                if (track.subtitleLabel.isNotBlank()) add(track.subtitleLabel)
                if (track.inProgress && track.durationMs > 0L) {
                    add(LibraryLogic.formatTimeLeft(track.remainingMs))
                }
            }.joinToString(" · ")
            TextMMD(
                sub,
                style = MaterialTheme.typography.bodySmall,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
            )
        }
        Spacer(Modifier.width(10.dp))
        if (!track.inProgress && track.durationMs > 0L) {
            TextMMD(
                LibraryLogic.formatDuration(track.durationMs),
                style = MaterialTheme.typography.labelMedium,
                fontWeight = if (active) FontWeight.Bold else FontWeight.Medium,
                maxLines = 1,
            )
        }
        Box(Modifier.width(20.dp), contentAlignment = Alignment.CenterEnd) {
            if (track.supportsResume && track.isListened) {
                TextMMD("✓", style = MaterialTheme.typography.labelMedium, fontWeight = FontWeight.Bold)
            }
        }
    }
}
