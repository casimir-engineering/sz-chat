package org.telegram.friends

import android.media.AudioAttributes
import android.media.AudioFormat
import android.media.AudioTrack
import kotlinx.coroutines.NonCancellable
import kotlinx.coroutines.awaitCancellation
import kotlinx.coroutines.delay
import kotlinx.coroutines.withContext
import kotlin.math.PI
import kotlin.math.cos
import kotlin.math.floor
import kotlin.math.sin

// What a person hears while the connection of a call is gone: with the phone at the ear nobody
// sees "Reconnecting…". Two short quiet notes every 3 seconds. Every app makes the same samples.
internal object CallTone {
    private const val ROUND = 3 * SAMPLE_HZ
    private const val LEVEL = 2000
    private const val EDGE = 720

    val samples: ShortArray by lazy {
        ShortArray(ROUND).also { note(it, 0, 5760, 620); note(it, 7680, 7680, 480) }
    }

    private fun note(into: ShortArray, at: Int, length: Int, hertz: Int) {
        for (i in 0 until length) {
            val edge = minOf(i, length - 1 - i)
            val loud = if (edge >= EDGE) 1.0 else 0.5 - 0.5 * cos(PI * edge / EDGE)
            into[at + i] = floor(LEVEL * loud * sin(2 * PI * hertz * i / SAMPLE_HZ) + 0.5).toInt().toShort()
        }
    }

    /** Plays until it is cancelled, with the call's own attributes and so wherever the call is heard. */
    suspend fun play(attributes: AudioAttributes) {
        // The call goes on without the tone if there is no output left for it.
        val track = runCatching { open(attributes) }.getOrNull() ?: return
        try {
            awaitCancellation()
        } finally {
            // Android fades a paused track out. Releasing it at once would cut that off with a click.
            if (runCatching { track.pause() }.isSuccess) withContext(NonCancellable) { delay(60) }
            track.release()
        }
    }

    private fun open(attributes: AudioAttributes): AudioTrack {
        val track = AudioTrack.Builder().setAudioAttributes(attributes)
            .setAudioFormat(AudioFormat.Builder().setEncoding(AudioFormat.ENCODING_PCM_16BIT)
                .setChannelMask(AudioFormat.CHANNEL_OUT_MONO).setSampleRate(SAMPLE_HZ).build())
            .setTransferMode(AudioTrack.MODE_STATIC).setBufferSizeInBytes(ROUND * 2).build()
        try {
            check(track.write(samples, 0, ROUND) == ROUND)
            check(track.setLoopPoints(0, ROUND, -1) == AudioTrack.SUCCESS)
            track.play()
            return track
        } catch (failure: RuntimeException) {
            track.release()
            throw failure
        }
    }
}
