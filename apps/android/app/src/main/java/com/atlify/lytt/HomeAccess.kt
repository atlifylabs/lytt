package com.atlify.lytt

import com.atlify.heim.HomeAccessActivity
import com.atlify.lytt.ffi.phoneHome
import java.io.File

class HomeAccess : HomeAccessActivity() {
    override fun dark(systemDark: Boolean): Boolean =
        com.atlify.core.AtlifyAppearancePrefs.load(this).resolveDark(systemDark)

    override fun phone(action: String, input: String): String =
        phoneHome(File(filesDir, "lytt-sync").absolutePath,
            if (intent.getBooleanExtra("audio", false)) "audio-$action" else action, input)
}
