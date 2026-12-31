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
import com.atlify.eink.ui.StatusFooter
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
        NavRow(label = "Now Playing", value = "Pick up from Desktop over Iroh", onClick = {})
        NavRow(label = "Queue", value = "Synced Up-Next queue", onClick = {})
        NavRow(label = "Podcasts", value = "Subscribed shows & episodes", onClick = {})
        NavRow(label = "Music", value = "Local & synced library", onClick = {})
        NavRow(label = "Playlists", value = "Synced playlists", onClick = {})
        NavRow(label = "Paired Devices", value = "Desktop & Heim home node", onClick = {})
        SwitchRow(
            label = "Local / Direct only",
            checked = localOnly,
            onCheckedChange = { localOnly = it },
            showDivider = false,
        )
        StatusFooter(message = "Ready to hand off playback over /atlify/lytt/sync/1")
    }
}
