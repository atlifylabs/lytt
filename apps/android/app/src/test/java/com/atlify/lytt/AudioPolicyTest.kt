package com.atlify.lytt

import org.junit.Assert.*
import org.junit.Test

class AudioPolicyTest {
    @Test fun aSlowDecoderCannotUndoButtonPressesOrReverseElapsedTime() {
        val clock = PlaybackClock()
        assertEquals(15_000L, clock.read(15_000, 5))
        assertEquals(15_000L, clock.read(14_996, 8))
        clock.seek(4_000, 100)
        assertEquals(4_000L, clock.read(15_010, 300))
        assertEquals(4_015L, clock.read(4_015, 320))
        clock.seek(34_015, 500)
        assertEquals(34_015L, clock.read(4_030, 620))
        assertEquals(33_000L, clock.read(33_000, 3000))
    }

    @Test fun typographicApostrophesMatchAcrossArtistAndTitle() {
        val t = Track(1, "We’re here", "North Field", "", 2000, "track", 0, "Library", false)
        assertEquals(listOf(t), LibraryLogic.searchTracks(listOf(t), "north WE'RE"))
        assertTrue(LibraryLogic.searchTracks(listOf(t), "north wrong").isEmpty())
    }

    @Test fun aLongerBufferRemainsBoundedAndKeepsTheMostRecentParts() {
        val window = StreamWindow("test", 500, 100, capacity = 3)
            .read(0).read(100).read(200).read(0).read(400)
        assertEquals(listOf(4L, 0L, 2L), window.parts)
    }

    @Test fun backupsIncludeOfflineDownloadsButNotStreamOnlyTracks() {
        val t = Track(1, "Talk", "Speaker", "", 2000, "track", 0, "Library", true)
        val audio = AudioCopy("one", 5L, true, true, false, false)
        val only = t.copy(copyInfo = audio.copy(id = "two", downloaded = false))
        val copy = t.copy(copyInfo = audio)
        val index = mapOf("track" to BackupSource("one", false, 5))
        assertEquals(index.values.toList(), SharedAudio.backupCandidates(index, listOf(only, copy)))
        assertEquals(index.values.toList(), SharedAudio.backupCandidates(emptyMap(), listOf(only, copy)))
    }

    @Test fun quotasUseDecimalBytesAndKeepExistingLimits() {
        val plan = DevicePlan("example", 1, false, 1024, false, false, "")
        assertEquals(1_073_741_824L, plan.bytes)
        val options = DevicePlan.limits.map { plan.copy(limit = it) }
        assertEquals(options.size, options.map { it.label }.distinct().size)
        assertEquals(250_000_000L, options.first().bytes)
        assertEquals(3_000_000_000L, options.single { it.label == "3 GB" }.bytes)
        assertEquals(100_000_000_000L, options.last().bytes)
    }

    @Test fun wifiOnlyExcludesMixedCellularAndUnknownRoutes() {
        assertTrue(AudioPolicy.localTransport(true, false, false))
        assertTrue(AudioPolicy.localTransport(false, true, false))
        assertFalse(AudioPolicy.localTransport(true, false, true))
        assertFalse(AudioPolicy.localTransport(false, false, true))
        assertFalse(AudioPolicy.localTransport(false, false, false))
    }

    @Test fun brokenSourcesDoNotBlockLaterTracks() {
        val ids = listOf("a", "b", "c", "d")
        assertEquals(listOf("c", "d", "a", "b"), SharedAudio.retryOrder(ids, "b") { it })
        assertEquals(ids, SharedAudio.retryOrder(ids, "d") { it })
        assertEquals(ids, SharedAudio.retryOrder(ids, "removed") { it })
    }

    @Test fun tapsAndTailProbesDoNotFillGapsInTheBuffer() {
        val first = StreamWindow("test", 450, 100).read(10)
        assertSame(first, first.read(90))
        val seek = first.read(449)
        assertEquals(listOf(4L, 0L), seek.parts)
        assertEquals(1f, seek.ranges().first().second)
        assertEquals(listOf(0L, 4L), seek.read(0).parts)
        assertEquals(listOf(1L, 0L), seek.read(0).read(180).parts)
    }
}
