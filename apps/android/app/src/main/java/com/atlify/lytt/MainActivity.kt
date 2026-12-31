package com.atlify.lytt

import android.content.Intent
import android.graphics.Color as AndroidColor
import android.os.Bundle
import androidx.activity.ComponentActivity
import androidx.activity.compose.setContent
import androidx.compose.foundation.isSystemInDarkTheme
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.runtime.Composable
import androidx.compose.runtime.SideEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.core.view.WindowInsetsControllerCompat
import com.atlify.core.AtlifyAppearance
import com.atlify.core.AtlifyAppearancePrefs
import com.atlify.eink.ui.AtlifyEinkTheme
import com.atlify.eink.ui.EinkScreen
import com.atlify.eink.ui.NavRow
import com.atlify.eink.ui.StatusFooter
import com.atlify.eink.ui.SwitchRow

class MainActivity : ComponentActivity() {
    private var intentDarkOverride by mutableStateOf<Boolean?>(null)

    private fun readDarkOverride(intent: Intent?): Boolean? {
        if (intent == null) return null
        if (intent.hasExtra("dark")) return intent.getBooleanExtra("dark", false)
        return when (intent.getStringExtra("theme")?.lowercase()) {
            "dark" -> true
            "light" -> false
            else -> null
        }
    }

    override fun onNewIntent(intent: Intent) {
        super.onNewIntent(intent)
        setIntent(intent)
        intentDarkOverride = readDarkOverride(intent)
    }

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        intentDarkOverride = readDarkOverride(intent)
        val savedAppearance = AtlifyAppearancePrefs.load(this)
        setContent {
            var appearance by remember { mutableStateOf(savedAppearance) }
            val isDark = intentDarkOverride ?: appearance.resolveDark(isSystemInDarkTheme())
            SideEffect {
                @Suppress("DEPRECATION")
                window.statusBarColor = if (isDark) AndroidColor.BLACK else AndroidColor.WHITE
                @Suppress("DEPRECATION")
                window.navigationBarColor = if (isDark) AndroidColor.BLACK else AndroidColor.WHITE
                val ctrl = WindowInsetsControllerCompat(window, window.decorView)
                ctrl.isAppearanceLightStatusBars = !isDark
                ctrl.isAppearanceLightNavigationBars = !isDark
            }
            AtlifyEinkTheme(appearance = appearance, darkOverride = intentDarkOverride) {
                LyttHomeScreen(
                    appearance = appearance,
                    onCycleAppearance = {
                        val next = appearance.next()
                        appearance = next
                        intentDarkOverride = null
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
        Column(
            modifier = Modifier
                .weight(1f)
                .fillMaxWidth()
                .verticalScroll(rememberScrollState()),
        ) {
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
        }
        StatusFooter(message = "Ready to hand off playback over /atlify/lytt/sync/1")
    }
}
