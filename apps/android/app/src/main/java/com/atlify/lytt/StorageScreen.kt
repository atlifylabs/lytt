package com.atlify.lytt

import androidx.activity.compose.BackHandler
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.MaterialTheme
import androidx.compose.runtime.*
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.unit.dp
import com.atlify.eink.ui.EinkScreen
import com.mudita.mmd.components.text.TextMMD
import kotlinx.coroutines.delay
import org.json.JSONObject

internal data class DevicePlan(
    val device: String,
    val revision: Long,
    val automatic: Boolean,
    val limit: Int,
    val backup: Boolean,
    val manageable: Boolean,
    val pairing: String,
) {
    val bytes get() = decimal[limit] ?: (limit.toLong() * 1024 * 1024)
    val label get() = when {
        bytes < 1_000_000_000 -> "${bytes / 1_000_000} MB"
        bytes % 1_000_000_000 == 0L -> "${bytes / 1_000_000_000} GB"
        else -> java.lang.String.format(java.util.Locale.ROOT, "%.2f GB", bytes / 1e9)
    }
    fun json() = JSONObject().put("device", device).put("revision", revision)
        .put("automatic", automatic).put("limit_mib", limit).put("backup_all", backup)
        .put("manageable", manageable).put("pairing", pairing).toString()

    companion object {
        private val decimal = listOf(250, 500, 1000, 2000, 3000, 4000, 5000, 6000, 8000, 10000, 15000, 20000, 30000, 50000, 100000)
            .associate { mb -> val bytes = mb * 1_000_000L; (bytes / 1_048_576).toInt() to bytes }
        val limits = decimal.keys.toList()
        fun parse(text: String) = JSONObject(text).let {
            DevicePlan(it.getString("device"), it.getLong("revision"), it.getBoolean("automatic"),
                it.getInt("limit_mib"), it.getBoolean("backup_all"), it.getBoolean("manageable"), it.optString("pairing"))
        }
    }
}

@Composable
internal fun StorageScreen(connected: Boolean, onBack: () -> Unit) {
    val app = LocalContext.current.applicationContext
    var remote by remember { mutableStateOf(false) }
    var confirm by remember { mutableStateOf<Pair<DevicePlan, String>?>(null) }
    val mine by SharedAudio.myStorage.collectAsState()
    val computer by SharedAudio.computerStorage.collectAsState()
    val busy by SharedAudio.savingPlan.collectAsState()
    val status by SharedAudio.downloadStatus.collectAsState()
    val plan = if (remote) computer.takeIf { connected } else mine
    val target = if (remote) "computer" else "phone"
    LaunchedEffect(connected) {
        while (true) {
            SharedAudio.refreshStorage(app, connected)
            delay(4000L)
        }
    }
    var choosing by remember { mutableStateOf(false) }
    if (choosing && plan != null) {
        BackHandler { choosing = false }
        EinkScreen(title = "Download limit", onBack = { choosing = false }) {
            Column(Modifier.fillMaxWidth().verticalScroll(rememberScrollState()).padding(12.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
                DevicePlan.limits.forEach { key ->
                    val option = plan.copy(limit = key)
                    if (plan.limit == key) PrimaryButton(option.label, Modifier.fillMaxWidth()) { choosing = false }
                    else SecondaryButton(option.label, Modifier.fillMaxWidth(), !busy && (!remote || plan.manageable)) {
                        SharedAudio.updateStorage(app, option, remote)
                        choosing = false
                    }
                }
            }
        }
        return
    }
    confirm?.let { (next, explanation) ->
        BackHandler { confirm = null }
        ConfirmScreen("Allow changes?", explanation, "Allow", { confirm = null }) {
            SharedAudio.updateStorage(app, next, remote)
            confirm = null
        }
        return
    }
    EinkScreen(title = "Storage", onBack = onBack) {
        Column(Modifier.fillMaxSize().verticalScroll(rememberScrollState())) {
            Row(Modifier.fillMaxWidth().padding(16.dp), horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                if (remote) {
                    SecondaryButton("Phone", Modifier.weight(1f)) { remote = false }
                    PrimaryButton("Computer", Modifier.weight(1f)) {}
                } else {
                    PrimaryButton("Phone", Modifier.weight(1f)) {}
                    SecondaryButton("Computer", Modifier.weight(1f)) { remote = true }
                }
            }
            if (plan == null) {
                Detail(if (remote) "Open Lytt on the paired computer to see its settings." else "Reading storage settings…")
                return@Column
            }
            val editable = !busy && (!remote || plan.manageable)
            if (remote && !plan.manageable) {
                Detail("Read only. To change these settings, allow changes from your phone in Lytt on the computer.")
            }
            @Composable fun Setting(name: String, on: Boolean, change: (Boolean) -> Unit) {
                if (editable) SettingsSwitchRow(name, on, change)
                else Detail("$name · ${if (on) "On" else "Off"}")
            }
            Setting("Download automatically", plan.automatic) { on ->
                if (on) confirm = plan.copy(automatic = true) to
                    "Save available tracks on the $target up to ${plan.label}? This keeps existing files and skips removed downloads."
                else SharedAudio.updateStorage(app, plan.copy(automatic = false), remote)
            }
            Row(Modifier.fillMaxWidth().padding(16.dp), verticalAlignment = androidx.compose.ui.Alignment.CenterVertically) {
                TextMMD("Download limit", Modifier.weight(1f), style = MaterialTheme.typography.bodyMedium)
                SecondaryButton(plan.label, Modifier.width(124.dp), editable) { choosing = true }
            }
            if (!remote && plan.automatic && status.isNotEmpty()) Detail(status)
            Detail(if (remote) "Counts local library files. Reducing the limit never deletes tracks."
                else "Lytt saves downloads on Wi-Fi while open. Your original files don’t count. Lowering the limit keeps existing downloads.")
            Setting("Back up all to Heim", plan.backup) { on ->
                if (on) {
                    val sources = SharedAudio.sources.value.values.filterNot { it.backedUp }.distinctBy { it.id }
                    val size = android.text.format.Formatter.formatFileSize(app, sources.sumOf { it.size })
                    val amount = if (remote) "downloads and imports" else "${sources.size} tracks ($size) and new files"
                    confirm = plan.copy(backup = true) to
                        "Back up $amount from the $target, including tags and artwork, when Heim audio is enabled? Check free space in Heim first."
                } else SharedAudio.updateStorage(app, plan.copy(backup = false), remote)
            }
            if (!remote) {
                if (connected || plan.manageable) {
                    Setting("Allow computer changes", plan.manageable) { on ->
                        if (on) confirm = plan.copy(manageable = true) to
                            "Allow this paired computer to change automatic downloads, the limit and Heim backup on this phone, and remove Lytt downloads with another copy? Original files stay on the phone."
                        else SharedAudio.updateStorage(app, plan.copy(manageable = false))
                    }
                } else Detail("Connect a computer to allow changes from it.")
            }
        }
    }
}

@Composable
private fun Detail(text: String) {
    TextMMD(text, modifier = Modifier.padding(horizontal = 16.dp, vertical = 10.dp), style = MaterialTheme.typography.bodyMedium)
}
