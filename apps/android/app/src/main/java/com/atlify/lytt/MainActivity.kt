package com.atlify.lytt

import android.Manifest
import android.content.ClipData
import android.content.ClipboardManager
import android.content.Context
import android.content.Intent
import android.content.pm.PackageManager
import android.graphics.Color as AndroidColor
import android.net.Uri
import android.os.Bundle
import android.provider.Settings
import androidx.activity.ComponentActivity
import androidx.activity.compose.setContent
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.isSystemInDarkTheme
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.SideEffect
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.core.content.ContextCompat
import androidx.core.view.WindowInsetsControllerCompat
import com.atlify.core.AtlifyAppearance
import com.atlify.core.AtlifyAppearancePrefs
import com.atlify.eink.ui.AtlifyEinkTheme

class MainActivity : ComponentActivity() {
    private lateinit var stateStore: TrackStateStore
    private lateinit var mediaLibrary: MediaLibrary
    private val playlistStore = PlaylistStore()

    private var resumed by mutableStateOf(true)
    private var hasPermission by mutableStateOf(false)
    private var hasCameraPermission by mutableStateOf(false)
    private var pendingScanAction: (() -> Unit)? = null
    private var localTracks by mutableStateOf<List<Track>>(emptyList())
    private val tracks get() = localTracks + SharedAudio.cards.value
    private var playlists by mutableStateOf<List<PlaylistModel>>(emptyList())
    private var musicStatus by mutableStateOf(StatusFilter.ALL)
    private var musicSort by mutableStateOf(SortOrder.RECENTLY_ADDED)
    private var podcastSort by mutableStateOf(SortOrder.NEWEST)
    private var podcastStatus by mutableStateOf(StatusFilter.ALL)
    private var bookSort by mutableStateOf(SortOrder.TITLE_ASC)
    private var bookStatus by mutableStateOf(StatusFilter.ALL)
    private var appearance by mutableStateOf(AtlifyAppearance.SYSTEM)
    private var intentDarkOverride by mutableStateOf<Boolean?>(null)

    private val permissionLauncher = registerForActivityResult(
        ActivityResultContracts.RequestPermission()
    ) { granted ->
        hasPermission = granted
        if (granted) reloadAll()
    }

    private val cameraPermissionLauncher = registerForActivityResult(
        ActivityResultContracts.RequestPermission()
    ) { granted ->
        hasCameraPermission = granted
        val action = pendingScanAction
        pendingScanAction = null
        if (granted) action?.invoke()
    }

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
        appearance = AtlifyAppearancePrefs.load(this)

        stateStore = TrackStateStore(this)
        stateStore.importSnapshotIfEmpty()
        stateStore.exportSnapshot()
        mediaLibrary = MediaLibrary(this, stateStore)
        val prefs = getSharedPreferences("kompakt_music", Context.MODE_PRIVATE)
        musicStatus = StatusFilter.fromName(prefs.getString("music_status", null))
        musicSort = SortOrder.fromName(prefs.getString("music_sort", null))
        podcastSort = SortOrder.fromName(prefs.getString("podcast_sort", SortOrder.NEWEST.name))
        podcastStatus = StatusFilter.fromName(prefs.getString("podcast_status", prefs.getString("status_filter", null)))
        bookSort = SortOrder.fromName(prefs.getString("book_sort", SortOrder.TITLE_ASC.name))
        bookStatus = StatusFilter.fromName(prefs.getString("book_status", null))

        hasPermission = ContextCompat.checkSelfPermission(
            this,
            Manifest.permission.READ_EXTERNAL_STORAGE
        ) == PackageManager.PERMISSION_GRANTED
        hasCameraPermission = ContextCompat.checkSelfPermission(
            this,
            Manifest.permission.CAMERA
        ) == PackageManager.PERMISSION_GRANTED

        if (hasPermission) {
            reloadAll()
        } else {
            permissionLauncher.launch(Manifest.permission.READ_EXTERNAL_STORAGE)
        }

        LyttSyncService.ensureRunning(this)

        setContent {
            val syncState by LyttSyncService.syncStateFlow.collectAsState()
            LaunchedEffect(syncState.filesVersion) {
                if (syncState.filesVersion > 0L && hasPermission) {
                    reloadAll()
                }
            }
            LaunchedEffect(resumed, hasPermission, syncState.connectedCount) {
                if (resumed && hasPermission && syncState.connectedCount > 0) {
                    try {
                        while (true) {
                            SharedAudio.pollPlayer(applicationContext)
                            kotlinx.coroutines.delay(3_000L)
                        }
                    } finally {
                        SharedAudio.peer.value = null
                    }
                }
            }
            val shared by SharedAudio.cards.collectAsState()
            val revision by SharedAudio.revision.collectAsState()
            LaunchedEffect(shared) {
                PlaybackController.refreshTrackMetadata(tracks.associateBy { it.path })
            }
            LaunchedEffect(resumed, hasPermission, syncState.connectedCount, localTracks, revision) {
                if (resumed && hasPermission) {
                    SharedAudio.check(applicationContext, localTracks, false)
                    var round = 0
                    while (true) {
                        if (round > 0 || SharedAudio.enabled(applicationContext)) {
                            SharedAudio.check(applicationContext, localTracks, round % 4 == 0)
                        }
                        kotlinx.coroutines.delay(15_000L)
                        round++
                    }
                }
            }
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
            CompositionLocalProvider(LocalResumed provides resumed) {
                AtlifyEinkTheme(appearance = appearance, darkOverride = intentDarkOverride) {
                    MusicApp(
                        hasPermission = hasPermission,
                        canWriteFiles = playlistStore.canWrite(),
                        tracks = localTracks + shared,
                        playlists = playlists,
                        musicSort = musicSort,
                        musicStatus = musicStatus,
                        onMusicStatusChange = { next ->
                            musicStatus = next
                            prefs.edit().putString("music_status", next.name).apply()
                        },
                        podcastSort = podcastSort,
                        podcastStatus = podcastStatus,
                        bookSort = bookSort,
                        bookStatus = bookStatus,
                        appearance = appearance,
                        syncState = syncState,
                        onAppearanceChange = { next ->
                            appearance = next
                            intentDarkOverride = null
                            AtlifyAppearancePrefs.save(this, next)
                        },
                        onToggleDesktopSync = { enabled ->
                            LyttSyncService.setSyncEnabled(this, enabled)
                        },
                        onToggleDirectOnly = { directOnly ->
                            LyttSyncService.setDirectOnly(this, directOnly)
                        },
                        onRequestCameraForScan = { onGranted ->
                            if (ContextCompat.checkSelfPermission(this, Manifest.permission.CAMERA) == PackageManager.PERMISSION_GRANTED) {
                                hasCameraPermission = true
                                onGranted()
                            } else {
                                pendingScanAction = onGranted
                                cameraPermissionLauncher.launch(Manifest.permission.CAMERA)
                            }
                        },
                        onBeginPairing = { LyttSyncService.beginPairing(180L) },
                        onCancelPairing = { LyttSyncService.cancelPairing() },
                        onScannedDesktopTicket = { ticket -> LyttSyncService.pairWithDesktop(ticket) },
                        onCopyTicket = { ticket ->
                            val cm = getSystemService(ClipboardManager::class.java)
                            cm?.setPrimaryClip(ClipData.newPlainText("Lytt pairing ticket", ticket))
                        },
                        onRevokePeer = { id -> LyttSyncService.revokePeer(id) },
                        onRequestPermission = {
                            permissionLauncher.launch(Manifest.permission.READ_EXTERNAL_STORAGE)
                        },
                        onOpenAllFilesSettings = {
                            val intent = Intent(
                                Settings.ACTION_MANAGE_APP_ALL_FILES_ACCESS_PERMISSION,
                                Uri.parse("package:$packageName")
                            )
                            startActivity(intent)
                        },
                        onMusicSortChange = { next ->
                            musicSort = next
                            prefs.edit().putString("music_sort", next.name).apply()
                        },
                        onResetMusicSort = {
                            musicSort = SortOrder.RECENTLY_ADDED
                            musicStatus = StatusFilter.ALL
                            prefs.edit().putString("music_sort", musicSort.name)
                                .putString("music_status", musicStatus.name).apply()
                        },
                        onPodcastSortChange = { next ->
                            podcastSort = next
                            prefs.edit().putString("podcast_sort", next.name).apply()
                        },
                        onPodcastStatusChange = { next ->
                            podcastStatus = next
                            prefs.edit().putString("podcast_status", next.name).apply()
                        },
                        onResetPodcastFilters = {
                            podcastStatus = StatusFilter.ALL
                            podcastSort = SortOrder.NEWEST
                            prefs.edit()
                                .putString("podcast_status", StatusFilter.ALL.name)
                                .putString("podcast_sort", SortOrder.NEWEST.name)
                                .apply()
                        },
                        onBookSortChange = { next ->
                            bookSort = next
                            prefs.edit().putString("book_sort", next.name).apply()
                        },
                        onBookStatusChange = { next ->
                            bookStatus = next
                            prefs.edit().putString("book_status", next.name).apply()
                        },
                        onResetBookFilters = {
                            bookStatus = StatusFilter.ALL
                            bookSort = SortOrder.TITLE_ASC
                            prefs.edit()
                                .putString("book_status", StatusFilter.ALL.name)
                                .putString("book_sort", SortOrder.TITLE_ASC.name)
                                .apply()
                        },
                        onRefresh = { reloadAll() },
                        onPlayContext = { contextName, list, idx ->
                            PlaybackController.playContext(this, contextName, list, idx)
                        },
                        onPlayNext = { track ->
                            PlaybackController.playNext(this, track)
                        },
                        onAddToQueue = { track ->
                            PlaybackController.addToQueue(this, track)
                        },
                        onToggleListened = { track ->
                            stateStore.setListened(track.path, !track.isListened)
                            reloadAll()
                        },
                        onResetProgress = { track ->
                            stateStore.savePosition(track.path, 0L, markListened = false)
                            reloadAll()
                        },
                        onDeleteTrack = { track ->
                            PlaybackController.onTrackDeleted(track.path)
                            if (mediaLibrary.deleteTrack(track, playlistStore)) {
                                reloadAll()
                            }
                        },
                        onCreatePlaylist = { name, initialTracks ->
                            val created = playlistStore.createPlaylist(name, initialTracks)
                            if (created != null) reloadAll()
                            created?.name
                        },
                        onRenamePlaylist = { pl, newName ->
                            val renamed = playlistStore.renamePlaylist(pl, newName)
                            if (renamed != null) reloadAll()
                            renamed
                        },
                        onDeletePlaylist = { pl ->
                            if (playlistStore.deletePlaylist(pl)) reloadAll()
                        },
                        onAddTracksToPlaylist = { pl, toAdd ->
                            val byPath = tracks.associateBy { it.path }
                            if (playlistStore.addTracks(pl, toAdd, byPath)) reloadAll()
                        },
                        onSavePlaylistTracks = { pl, ordered ->
                            if (playlistStore.savePlaylist(pl, ordered)) reloadAll()
                        },
                    )
                }
            }
        }
    }

    override fun onResume() {
        super.onResume()
        LyttHome.schedule(this)
        resumed = true
        hasPermission = ContextCompat.checkSelfPermission(
            this,
            Manifest.permission.READ_EXTERNAL_STORAGE
        ) == PackageManager.PERMISSION_GRANTED
        if (hasPermission) {
            stateStore.importSnapshotIfEmpty()
            reloadAll()
        }
    }

    override fun onPause() {
        resumed = false
        super.onPause()
    }

    private fun reloadAll() {
        localTracks = mediaLibrary.loadTracks()
        playlists = playlistStore.loadPlaylists()
        PlaybackController.refreshTrackMetadata(tracks.associateBy { it.path })
    }
}
