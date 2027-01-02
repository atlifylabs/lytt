package com.atlify.lytt

import androidx.compose.foundation.Canvas
import androidx.compose.foundation.gestures.awaitEachGesture
import androidx.compose.foundation.gestures.awaitFirstDown
import androidx.compose.foundation.gestures.drag
import androidx.compose.ui.draw.clipToBounds
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.StrokeCap
import androidx.compose.ui.graphics.StrokeJoin
import androidx.compose.ui.graphics.drawscope.clipRect
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.graphics.vector.path
import androidx.compose.foundation.border
import androidx.compose.foundation.layout.*
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.*
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.semantics.*
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import com.atlify.eink.ui.LocalEinkPalette
import com.mudita.mmd.components.text.TextMMD

@Composable
internal fun AudioLocation(copy: AudioCopy, subtitle: String = "") {
    val icon = when {
        copy.downloaded -> Icons.Filled.CheckCircle
        copy.computer -> Icons.Filled.Computer
        copy.home -> Icons.Filled.Home
        else -> Icons.Filled.LinkOff
    }
    Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(4.dp)) {
        Icon(icon, null, Modifier.size(15.dp), tint = LocalEinkPalette.current.ink)
        TextMMD(listOf(copy.label, subtitle.takeUnless { it == "Library" }.orEmpty())
            .filter(String::isNotBlank).joinToString(" · "),
            style = MaterialTheme.typography.bodySmall, maxLines = 1, overflow = TextOverflow.Ellipsis)
    }
}

@Composable
internal fun DownloadProgress(percent: Int) {
    val ink = LocalEinkPalette.current.ink
    val fraction = percent.coerceIn(0, 100) / 100f
    Column(Modifier.fillMaxWidth().heightIn(min = 52.dp).padding(horizontal = 16.dp),
        verticalArrangement = Arrangement.Center) {
        TextMMD(if (percent == 100) "Checking download…" else "Downloading · $percent%",
            style = MaterialTheme.typography.bodyMedium)
        Spacer(Modifier.height(6.dp))
        Canvas(Modifier.fillMaxWidth().height(9.dp).border(1.dp, ink).semantics {
            progressBarRangeInfo = ProgressBarRangeInfo(fraction, 0f..1f)
        }) {
            drawRect(ink, size = Size(size.width * fraction, size.height))
        }
    }
}

// Same 24-unit paths and stroke as the desktop queue actions.
private fun queueAction(next: Boolean) = ImageVector.Builder(
    if (next) "QueueNext" else "QueueLast", 24.dp, 24.dp, 24f, 24f
).apply {
    path(stroke = SolidColor(Color.Black), strokeLineWidth = 2f,
        strokeLineCap = StrokeCap.Round, strokeLineJoin = StrokeJoin.Round) {
        if (next) {
            moveTo(3f, 5f); horizontalLineTo(21f)
            moveTo(3f, 12f); horizontalLineTo(10f)
            moveTo(3f, 19f); horizontalLineTo(10f)
            moveTo(14f, 10f); lineTo(21f, 15f); lineTo(14f, 20f); close()
        } else {
            moveTo(3f, 5f); horizontalLineTo(20f)
            moveTo(3f, 11f); horizontalLineTo(11f)
            moveTo(3f, 17f); horizontalLineTo(10f)
            moveTo(17f, 11f); verticalLineTo(21f)
            moveTo(12f, 16f); horizontalLineTo(22f)
        }
    }
}.build()

internal val QueueNextIcon = queueAction(true)
internal val QueueLastIcon = queueAction(false)

@Composable
internal fun outputLabel(track: Track, remote: PlaybackState?, playing: Boolean, short: Boolean): String {
    val window by SharedAudio.buffer.collectAsState()
    val source = remote?.streamSource ?: window?.takeIf { it.id == track.copyInfo?.id }?.source
    val device = if (remote == null) "phone" else "computer"
    if (source == "loading" && playing) return if (short) "Computer · Loading…" else "Loading on computer…"
    val output = if (short) device.replaceFirstChar { it.uppercase() }
        else if (playing) "Playing on $device" else "Paused on $device"
    val origin = when (source) {
        "peer" -> if (remote == null) "From computer" else "From phone"
        "heim" -> "From Heim"
        else -> if (short) track.subtitleLabel else if (remote == null && track.copyInfo?.downloaded == true) "Downloaded" else return output
    }
    return if (origin.isBlank()) output else "$output · $origin"
}

/** Solid elapsed time, a hatched cache and a thin line for unfetched audio.
 * The cache is measured by byte range, so VBR files have approximate times.
 * Drag previews are local. Send just one seek when the gesture completes. */
@Composable
internal fun PlaybackRail(
    track: Track,
    remote: PlaybackState?,
    progress: Float,
    modifier: Modifier = Modifier,
    seek: ((Float) -> Unit)? = null,
) {
    val window by SharedAudio.buffer.collectAsState()
    val spans = remote?.buffered ?: window?.takeIf { it.id == track.copyInfo?.id && it.source != "local" }
        ?.ranges().orEmpty()
    val ink = LocalEinkPalette.current.ink
    val canvas = LocalEinkPalette.current.canvas
    val enabled = seek != null
    val onSeek by rememberUpdatedState(seek)
    var preview by remember(track.path) { mutableStateOf<Float?>(null) }
    val fraction = (preview ?: progress).coerceIn(0f, 1f)
    val dragTarget = if (!enabled) Modifier else Modifier.pointerInput(track.path, remote != null) {
        awaitEachGesture {
            val down = awaitFirstDown()
            val width = size.width.coerceAtLeast(1)
            preview = (down.position.x / width).coerceIn(0f, 1f)
            try {
                if (drag(down.id) { change ->
                    preview = (change.position.x / width).coerceIn(0f, 1f)
                    change.consume()
                }) preview?.let { onSeek?.invoke(it) }
            } finally {
                preview = null
            }
        }
    }
    Canvas(modifier.fillMaxWidth().height(if (enabled) 48.dp else 6.dp)
        .then(dragTarget).clipToBounds().semantics {
            contentDescription = if (spans.isEmpty()) "Playback position" else "Playback position and buffered audio"
            progressBarRangeInfo = ProgressBarRangeInfo(fraction, 0f..1f)
            if (enabled) setProgress { onSeek?.invoke(it.coerceIn(0f, 1f)); true }
        }) {
        val w = size.width
        val y = size.height / 2f
        val h = (if (enabled) 10.dp else 6.dp).toPx()
        val top = y - h / 2
        if (w <= 0f) return@Canvas
        drawLine(ink, Offset(0f,y), Offset(w,y), 1.dp.toPx())
        for ((a,b) in spans) {
            val left = (w * a).coerceIn(0f,w)
            val right = (w * b).coerceIn(left,w)
            clipRect(left, top, right, top + h) {
                drawRect(canvas, Offset(left,top), Size(right-left,h))
                var x = left - h
                while (x < right) {
                    drawLine(ink, Offset(x,top+h), Offset(x+h,top), 2.dp.toPx())
                    x += 5.dp.toPx()
                }
            }
        }
        drawRect(ink, Offset(0f, top), Size(w*fraction,h))
        if (enabled) {
            val radius = 9.dp.toPx().coerceAtMost(w/2)
            val center = Offset((w*fraction).coerceIn(radius,w-radius), y)
            drawCircle(canvas, radius + 2.dp.toPx(), center)
            drawCircle(ink, radius, center)
        }
    }
}
