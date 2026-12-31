package com.atlify.lytt

import android.os.Bundle
import androidx.activity.ComponentActivity
import androidx.activity.compose.setContent
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import com.atlify.eink.ui.EinkScreen
import com.atlify.eink.ui.NavRow
import com.atlify.eink.ui.SwitchRow
import com.mudita.mmd.ThemeMMD

class MainActivity : ComponentActivity() {
    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        setContent {
            ThemeMMD {
                LyttHomeScreen()
            }
        }
    }
}

@Composable
fun LyttHomeScreen() {
    var localOnly by remember { mutableStateOf(false) }
    EinkScreen(title = "Lytt") {
        NavRow(label = "Podcasts", value = "Offline-first over Iroh", onClick = {})
        NavRow(label = "Music", value = "Local library", onClick = {})
        NavRow(label = "Playlists", value = "Synced .m3u8 & catalog", onClick = {})
        NavRow(label = "Desktop Sync", value = "Pair via QR ticket (atlify1_)", onClick = {})
        SwitchRow(
            label = "Local / Direct only",
            checked = localOnly,
            onCheckedChange = { localOnly = it },
            showDivider = false,
        )
    }
}
