package com.atlify.lytt

import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.rememberScrollState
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
internal fun HeimScreen(connected: Boolean, onBack: () -> Unit) {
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
    val cards by SharedAudio.cards.collectAsState()
    val sources by SharedAudio.sources.collectAsState()
    val stored = remember(cards, sources) {
        (sources.values.filter { it.backedUp }.map { it.id } +
            cards.mapNotNull { it.copyInfo?.takeIf { c -> c.backedUp }?.id }).distinct().size
    }
    val desktop by SharedAudio.computerStorage.collectAsState()
    var confirmComputer by remember { mutableStateOf<DevicePlan?>(null) }
    LaunchedEffect(connected) {
        while (true) {
            SharedAudio.refreshStorage(context, connected)
            kotlinx.coroutines.delay(4000)
        }
    }
    confirmComputer?.let { target ->
        androidx.activity.compose.BackHandler { confirmComputer = null }
        ConfirmScreen("Back up computer?", "Include downloads and imports from your paired computer when it has audio access to Heim.", "Enable",
            { confirmComputer = null }, {
                SharedAudio.updateStorage(context, target.copy(backup = true), true)
                confirmComputer = null
            })
        return
    }
    val automatic = plan?.backup == true
    val batchStatus by SharedAudio.batchStatus.collectAsState()
    if (confirmAll) {
        androidx.activity.compose.BackHandler { confirmAll = false }
        val missing = SharedAudio.backupCandidates(sources, cards)
        val size = android.text.format.Formatter.formatFileSize(context, missing.sumOf { it.size })
        val count = if (missing.size == 1) "1 track" else "${missing.size} tracks"
        ConfirmScreen("Back up this phone?",
            "Back up $count ($size) and future downloads and imports on Wi-Fi. Includes tags and artwork. Check free space in Heim first. Deleting phone copies leaves backups on Heim.",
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
            TextMMD("Audio backup", modifier = Modifier.padding(16.dp), style = MaterialTheme.typography.titleLarge)
            TextMMD("Stream from Heim even when your computer is off. Audio and listening progress have separate permissions.", modifier = Modifier.padding(horizontal = 16.dp))
            if (stored > 0 || (audioEnabled && audioStatus == "Connected")) {
                val summary = if (stored == 1) "1 track on Heim" else "$stored tracks on Heim"
                TextMMD(if (audioEnabled && audioStatus == "Connected") summary else "$summary · Last known",
                    modifier = Modifier.padding(16.dp), style = MaterialTheme.typography.titleMedium)
            }
            if (File(SharedAudio.root(context), "membership.json").isFile) {
                SettingsSwitchRow("Audio access", audioEnabled) { SharedAudio.enable(context, it) }
                if (audioEnabled && audioStatus != "Connected") {
                    TextMMD(audioStatus.ifBlank { "Checking Heim…" }, modifier = Modifier.padding(16.dp))
                }
                if (audioEnabled) {
                    SettingsSwitchRow("Back up this phone", automatic) {
                        if (it) confirmAll = true else {
                            SharedAudio.batchStatus.value = ""
                            plan?.let { current -> SharedAudio.updateStorage(context, current.copy(backup = false)) }
                        }
                    }
                    if (automatic) TextMMD(batchStatus.ifBlank { "Automatic backup on Wi-Fi" }, modifier = Modifier.padding(16.dp))
                }
            } else if (HomeAccessActivity.hasPeer(context)) {
                SettingsNavRow(title = "Connect audio", detail = "Review file access in Heim", onClick = {
                    audioAccess.launch(android.content.Intent(context, HomeAccess::class.java).setAction("link").putExtra("audio", true))
                })
            } else {
                TextMMD("Install Heim to connect audio.", modifier = Modifier.padding(16.dp))
            }
            if (connected) desktop?.let { target ->
                if (target.manageable) {
                    SettingsSwitchRow("Back up computer", target.backup) {
                        if (it) confirmComputer = target
                        else SharedAudio.updateStorage(context, target.copy(backup = false), true)
                    }
                } else {
                    TextMMD(if (target.backup) "Computer backup · On" else "Computer backup · Off", modifier = Modifier.padding(16.dp))
                }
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
                        SettingsSwitchRow("Sync progress", state.enabled) { action(if (it) "enable" else "pause") }
                    }
                }
            }
        }
    }
}
