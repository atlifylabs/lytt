package com.atlify.lytt

import android.graphics.Color as AndroidColor
import android.os.Bundle
import androidx.activity.ComponentActivity
import androidx.activity.compose.setContent
import androidx.compose.foundation.isSystemInDarkTheme
import androidx.compose.runtime.Composable
import androidx.compose.runtime.SideEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.core.view.WindowInsetsControllerCompat
import com.atlify.core.AtlifyAppearance
import com.atlify.core.AtlifyAppearancePrefs
import com.atlify.eink.ui.AtlifyEinkTheme
import com.atlify.eink.ui.EinkScreen
import com.atlify.eink.ui.NavRow
import com.atlify.eink.ui.StatusFooter
import com.atlify.eink.ui.SwitchRow

class MainActivity : ComponentActivity() {
    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        val initialAppearance = if (intent?.getBooleanExtra("dark", false) == true) {
            AtlifyAppearance.DARK
        } else {
            AtlifyAppearancePrefs.load(this)
        }
        setContent {
            var appearance by remember { mutableStateOf(initialAppearance) }
            val isDark = appearance.resolveDark(isSystemInDarkTheme())
            SideEffect {
                @Suppress("DEPRECATION")
                window.statusBarColor = if (isDark) AndroidColor.BLACK else AndroidColor.WHITE
                @Suppress("DEPRECATION")
                window.navigationBarColor = if (isDark) AndroidColor.BLACK else AndroidColor.WHITE
                val ctrl = WindowInsetsControllerCompat(window, window.decorView)
                ctrl.isAppearanceLightStatusBars = !isDark
                ctrl.isAppearanceLightNavigationBars = !isDark
            }
            AtlifyEinkTheme(appearance = appearance) {
                LyttHomeScreen(
                    appearance = appearance,
                    onCycleAppearance = {
                        val next = appearance.next()
                        appearance = next
                        AtlifyAppearancePrefs.save(this, next)
                    },
                )
            }
        }
    }
}

@Composable
fun LyttHomeScreen(
    appearance: AtlifyAppearance,
    onCycleAppearance: () -> Unit,
) {
    var localOnly by remember { mutableStateOf(false) }
    EinkScreen(title = "Lytt") {
        NavRow(label = "Now Playing", value = "Pick up from Desktop over Iroh", onClick = {})
        NavRow(label = "Queue", value = "Synced Up-Next queue", onClick = {})
        NavRow(label = "Podcasts", value = "Subscribed shows & episodes", onClick = {})
        NavRow(label = "Music", value = "Local & synced library", onClick = {})
        NavRow(label = "Playlists", value = "Synced playlists", onClick = {})
        NavRow(label = "Paired Devices", value = "Desktop & Heim home node", onClick = {})
        NavRow(
            label = "Appearance",
            value = appearance.label,
            onClick = onCycleAppearance,
        )
        SwitchRow(
            label = "Local / Direct only",
            checked = localOnly,
            onCheckedChange = { localOnly = it },
            showDivider = false,
        )
        StatusFooter(message = "Ready to hand off playback over /atlify/lytt/sync/1")
    }
}
