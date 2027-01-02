package com.atlify.lytt

import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.text.selection.SelectionContainer
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.MaterialTheme
import androidx.compose.runtime.*
import androidx.compose.ui.Modifier
import androidx.compose.ui.unit.dp
import com.atlify.heim.HomeAccessActivity
import com.mudita.mmd.components.text.TextMMD
import java.io.File

internal data class HeimState(
    val device: String = "",
    val enabled: Boolean = false,
    val status: String = "Off",
    val more: Boolean = false,
    val busy: Boolean = false,
)

@Composable
internal fun HeimScreen(onBack: () -> Unit) {
    val context = androidx.compose.ui.platform.LocalContext.current
    val state = LyttHome.state.collectAsState().value
    var linked by remember { mutableStateOf(File(context.filesDir, "lytt-sync/heim/membership.json").isFile) }
    var notice by remember { mutableStateOf("") }
    fun action(name: String, uri: android.net.Uri? = null) {
        notice = ""
        LyttHome.action(context, name, uri)
    }
    val access = rememberLauncherForActivityResult(ActivityResultContracts.StartActivityForResult()) {
        if (it.resultCode == android.app.Activity.RESULT_OK) {
            linked = true
            action("load")
        }
    }
    val audioStatus by SharedAudio.status.collectAsState()
    val revision by SharedAudio.revision.collectAsState()
    val audioEnabled = remember(revision) { SharedAudio.enabled(context) }
    val audioAccess = rememberLauncherForActivityResult(ActivityResultContracts.StartActivityForResult()) {
        SharedAudio.refresh()
    }
    val picker = rememberLauncherForActivityResult(ActivityResultContracts.OpenDocument()) { uri ->
        if (uri != null) action("import", uri)
    }
    var confirmAll by remember { mutableStateOf(false) }
    val plan by SharedAudio.myStorage.collectAsState()
    LaunchedEffect(Unit) { SharedAudio.refreshStorage(context, false) }
    val automatic = plan?.backup == true
    val batchStatus by SharedAudio.batchStatus.collectAsState()
    if (confirmAll) {
        androidx.activity.compose.BackHandler { confirmAll = false }
        val sources by SharedAudio.sources.collectAsState()
        val missing = sources.values.filterNot { it.backedUp }.distinctBy { it.id }
        val size = android.text.format.Formatter.formatFileSize(context, missing.sumOf { it.size })
        ConfirmScreen("Back up all to Heim?",
            "Back up ${missing.size} tracks ($size) and new files in Music, Podcasts and Audiobooks on Wi-Fi. Includes tags and artwork. Check free space in Heim first. Deleting phone copies leaves backups on Heim.",
            "Enable", { confirmAll = false }, {
                SharedAudio.batchStatus.value = ""
                plan?.let { SharedAudio.updateStorage(context, it.copy(backup = true)) }
                confirmAll = false
            })
        return
    }
    LaunchedEffect(Unit) { action("load") }
    com.atlify.eink.ui.EinkScreen(title = "Heim", onBack = onBack) {
        Column(Modifier.fillMaxSize().verticalScroll(rememberScrollState())) {
            TextMMD("Audio", modifier = Modifier.padding(16.dp), style = MaterialTheme.typography.titleLarge)
            TextMMD("Play tracks from Heim when your computer is off. Hold a track to back it up. Audio and progress are separate permissions.", modifier = Modifier.padding(horizontal = 16.dp))
            if (File(SharedAudio.root(context), "membership.json").isFile) {
                SettingsNavRow(title = if (audioEnabled) "Pause audio" else "Enable audio",
                    detail = if (audioEnabled) audioStatus.ifBlank { "Checking Heim…" } else if (automatic) "Resumes automatic backup on Wi-Fi" else "No automatic uploads from this phone",
                    onClick = { SharedAudio.enable(context, !audioEnabled) })
                if (audioEnabled) {
                    SettingsSwitchRow("Back up all to Heim", automatic) {
                        if (it) confirmAll = true else {
                            SharedAudio.batchStatus.value = ""
                            plan?.let { current -> SharedAudio.updateStorage(context, current.copy(backup = false)) }
                        }
                    }
                    SettingsNavRow(title = "Sync audio now",
                        detail = batchStatus.ifBlank { if (automatic) "Automatic backup on Wi-Fi" else "Only tracks you choose are uploaded" },
                        onClick = { SharedAudio.refresh() })
                }
            } else if (HomeAccessActivity.hasPeer(context)) {
                SettingsNavRow(title = "Connect audio", detail = "Review file access in Heim", onClick = {
                    audioAccess.launch(android.content.Intent(context, HomeAccess::class.java).setAction("link").putExtra("audio", true))
                })
            } else {
                TextMMD("Install Heim to connect audio.", modifier = Modifier.padding(16.dp))
            }
            DottedDivider()
            TextMMD("Listening progress", modifier = Modifier.padding(16.dp), style = MaterialTheme.typography.titleLarge)
            TextMMD("Save your place in podcasts and audiobooks. This permission works without sharing audio files.", modifier = Modifier.padding(horizontal = 16.dp))
            when {
                state.busy -> TextMMD(state.status, modifier = Modifier.padding(16.dp))
                else -> {
                    if (notice.isNotEmpty() || state.status != "Off") {
                        TextMMD(notice.ifEmpty { state.status }, modifier = Modifier.padding(horizontal = 16.dp, vertical = 8.dp))
                    }
                    if (state.device.isEmpty() && !linked) {
                        if (HomeAccessActivity.hasPeer(context)) {
                            SettingsNavRow(title = "Connect to Heim", detail = "Approve Lytt on this phone", onClick = {
                                access.launch(android.content.Intent(context, HomeAccess::class.java).setAction("link"))
                            })
                        } else TextMMD("Install a matching version of Heim to connect. Direct sync works on its own.", modifier = Modifier.padding(16.dp))
                        SettingsNavRow(title = "Import setup file", detail = "For an earlier Heim node", onClick = {
                            runCatching { picker.launch(arrayOf("*/*")) }.onFailure { notice = "No document picker available" }
                        })
                    } else {
                        SettingsNavRow(title = if (state.enabled) "Pause sync" else "Enable sync", detail = "After playback changes and on open",
                            onClick = { action(if (state.enabled) "pause" else "enable") })
                        if (state.enabled) SettingsNavRow(title = "Sync now", onClick = { action("sync") })
                        if (state.device.isNotEmpty()) Column(Modifier.padding(16.dp)) {
                            TextMMD("This installation")
                            SelectionContainer { TextMMD(state.device, style = MaterialTheme.typography.bodyMedium) }
                        }
                    }
                }
            }
        }
    }
}
