package com.atlify.lytt

import android.content.Context
import android.net.ConnectivityManager
import android.net.NetworkCapabilities

internal object AudioPolicy {
    private fun prefs(context: Context) = context.getSharedPreferences("audio_policy", Context.MODE_PRIVATE)
    fun cellular(context: Context) = prefs(context).getBoolean("cellular", false)
    fun setCellular(context: Context, on: Boolean) = prefs(context).edit().putBoolean("cellular", on).apply()
    fun automatic(context: Context) = prefs(context).getBoolean("automatic", false)
    fun setAutomatic(context: Context, on: Boolean) {
        prefs(context).edit().putBoolean("automatic", on).apply()
        SharedAudio.refresh()
    }

    // Wi-Fi can be local-only. Do not require Internet validation to reach Heim.
    fun localTransport(wifi: Boolean, wired: Boolean, cellular: Boolean) = !cellular && (wifi || wired)
    fun localRoute(context: Context): Boolean {
        val cm = context.getSystemService(ConnectivityManager::class.java) ?: return false
        val caps = cm.getNetworkCapabilities(cm.activeNetwork) ?: return false
        return localTransport(caps.hasTransport(NetworkCapabilities.TRANSPORT_WIFI),
            caps.hasTransport(NetworkCapabilities.TRANSPORT_ETHERNET),
            caps.hasTransport(NetworkCapabilities.TRANSPORT_CELLULAR))
    }

    fun canStream(context: Context) = cellular(context) || localRoute(context)
}

// A read fetches the entire containing part. Mirror RangeReader's two-entry
// cache, including non-contiguous ranges after decoder probes and seeks.
internal data class StreamWindow(
    val id: String, val length: Long, val partBytes: Long, val parts: List<Long> = emptyList()
) {
    fun read(position: Long): StreamWindow {
        val index = position / partBytes
        if (parts.firstOrNull() == index) return this
        return copy(parts = (listOf(index) + parts.take(1)))
    }
    fun ranges() = parts.map {
        (it * partBytes).toFloat() / length to minOf(length, (it + 1) * partBytes).toFloat() / length
    }
}
