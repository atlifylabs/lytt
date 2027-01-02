package com.atlify.lytt

import androidx.compose.foundation.Canvas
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

@Composable
internal fun StreamBufferStrip(copy: AudioCopy?) {
    val cache by SharedAudio.buffer.collectAsState()
    val active = cache?.takeIf { it.id == copy?.id && !copy.downloaded }
    val ink = LocalEinkPalette.current.ink
    if (active == null) {
        Spacer(Modifier.height(4.dp))
        return
    }
    // The seek thumb shows elapsed time. These discrete marks represent
    // resident byte ranges. A seek never fills in the gap between two reads.
    Canvas(Modifier.fillMaxWidth().height(4.dp).padding(horizontal = 14.dp)
        .semantics { contentDescription = "Buffered audio" }) {
        for ((start, end) in active.ranges()) {
            val w = ((end - start) * size.width).coerceIn(2f, size.width.coerceAtLeast(2f))
            drawRect(ink, Offset((start * size.width).coerceAtMost(size.width - w), 0f), Size(w, size.height))
        }
    }
}
