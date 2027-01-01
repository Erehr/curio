package io.github.erehr.curio

import android.app.Service
import android.content.Intent
import android.graphics.Bitmap
import android.graphics.ColorSpace
import android.graphics.ImageDecoder
import android.media.AudioFormat
import android.media.MediaCodec
import android.media.MediaExtractor
import android.media.MediaFormat
import android.media.MediaMetadataRetriever
import android.os.Binder
import android.os.Build
import android.os.IBinder
import android.os.Parcel
import android.os.ParcelFileDescriptor
import android.os.Process
import android.util.Size
import java.io.File
import java.io.IOException
import java.io.OutputStream
import java.nio.ByteBuffer
import java.nio.channels.FileChannel
import java.util.concurrent.Executors
import java.util.concurrent.Semaphore
import org.json.JSONObject

/** What Android's own decoders make of a file, asked by `src/core/media/android.rs`. It has a process of its own, which a damaged file may end or have ended, and one too large for the memory too. */
class DecoderService : Service() {
    // what the person waits for doesn't stand behind the thumbnails, which leave the phone to them
    private val now = workers(Process.THREAD_PRIORITY_DEFAULT)
    private val meanwhile = workers(BACK)
    private val memory = Semaphore(MEGAPIXELS, true)

    private fun workers(priority: Int) = Executors.newFixedThreadPool(2) { work ->
        Thread {
            Process.setThreadPriority(priority)
            work.run()
        }
    }

    override fun onBind(intent: Intent): IBinder = object : Binder() {
        override fun onTransact(code: Int, data: Parcel, reply: Parcel?, flags: Int): Boolean {
            if (code != Decoders.ASK) return super.onTransact(code, data, reply, flags)
            val asked = JSONObject(data.readString()!!)
            val pipe = data.readFileDescriptor()!!
            (if (asked.optBoolean("now")) now else meanwhile).execute { answer(asked, pipe) }
            return true
        }
    }

    // what the decoders keep goes with it
    override fun onDestroy() = Process.killProcess(Process.myPid())

    private fun answer(asked: JSONObject, pipe: ParcelFileDescriptor) = ParcelFileDescriptor.AutoCloseOutputStream(pipe).use { to ->
        val out = Answer(to.channel)
        val file = File(asked.getString("file"))
        val max = asked.optInt("max")
        try {
            when (asked.getString("what")) {
                "probe" -> MediaMetadataRetriever().use { out.say(probe(file, it)) }
                "frame" -> MediaMetadataRetriever().use {
                    val said = probe(file, it)
                    val seconds = said.optDouble("duration", 0.0)
                    val at = asked.optDouble("at").takeIf { at -> !at.isNaN() && (seconds == 0.0 || at <= seconds) } ?: if (seconds > 0 && seconds < SHOWN_AT) seconds / 4 else SHOWN_AT
                    val frame = frame(it, at, max)
                    out.say(said)
                    out.picture(frame)
                }
                "frames" -> MediaMetadataRetriever().use {
                    it.setDataSource(file.path)
                    val times = asked.getJSONArray("times")
                    out.say(JSONObject())
                    for (i in 0 until times.length()) out.picture(frame(it, times.getDouble(i), max))
                }
                "picture" -> picture(file, max, true).let {
                    out.say(JSONObject())
                    out.picture(it)
                }
                "copy" -> picture(file, max, false).let {
                    out.say(JSONObject())
                    val seenThrough = it.hasAlpha() && isSeenThrough(it)
                    it.compress(if (seenThrough) Bitmap.CompressFormat.PNG else Bitmap.CompressFormat.JPEG, QUALITY, out.stream())
                    // hundreds of megabytes, which nothing else would let go soon
                    it.recycle()
                }
                "sound" -> sound(file, asked.optInt("seconds", Int.MAX_VALUE), out)
            }
            out.end()
        } catch (e: Throwable) {
            // among them that nobody reads any more
            out.fail("Android can't read this file: ${e.message ?: e.javaClass.simpleName}")
        }
    }

    /** What is known without decoding it, `video` and `audio` as media types. */
    private fun probe(file: File, reader: MediaMetadataRetriever): JSONObject {
        reader.setDataSource(file.path)
        val said = JSONObject()
        val length = reader.extractMetadata(MediaMetadataRetriever.METADATA_KEY_DURATION)?.toLongOrNull()
        length?.let { said.put("duration", it / 1000.0) }
        said.put("title", reader.extractMetadata(MediaMetadataRetriever.METADATA_KEY_TITLE))
        said.put("artist", listOf(MediaMetadataRetriever.METADATA_KEY_ARTIST, MediaMetadataRetriever.METADATA_KEY_AUTHOR, MediaMetadataRetriever.METADATA_KEY_ALBUMARTIST).firstNotNullOfOrNull { reader.extractMetadata(it) })
        val tracks = MediaExtractor()
        try {
            tracks.setDataSource(file.path)
            val formats = (0 until tracks.trackCount).map(tracks::getTrackFormat)
            val seen = formats.indexOfFirst { it.type.startsWith("video/") }
            formats.getOrNull(seen)?.let {
                said.put("video", it.type)
                said.put("width", it.number(MediaFormat.KEY_WIDTH)?.toInt())
                said.put("height", it.number(MediaFormat.KEY_HEIGHT)?.toInt())
                said.put("rotation", it.number(MediaFormat.KEY_ROTATION)?.toInt())
                val frames = reader.extractMetadata(MediaMetadataRetriever.METADATA_KEY_VIDEO_FRAME_COUNT)?.toLongOrNull()
                val micros = it.number(MediaFormat.KEY_DURATION)?.toDouble()
                val rate = if (frames != null && micros != null && micros > 0) frames * 1e6 / micros else it.number(MediaFormat.KEY_FRAME_RATE)?.toDouble() ?: rate(tracks, seen)
                // times in whole milliseconds leave it a little off
                said.put("fps", rate?.let { listOf(Math.round(it).toDouble(), Math.round(it * 1.001) / 1.001).firstOrNull { even -> Math.abs(even - it) < it * 0.0005 } ?: it })
            }
            formats.firstOrNull { it.type.startsWith("audio/") }?.let {
                said.put("audio", it.type)
                said.put("channels", it.number(MediaFormat.KEY_CHANNEL_COUNT)?.toInt())
                said.put("sample_rate", it.number(MediaFormat.KEY_SAMPLE_RATE)?.toInt())
            }
        } finally {
            tracks.release()
        }
        return said
    }

    /** Frames in a second by when the first of them show, for a file that doesn't say. */
    private fun rate(tracks: MediaExtractor, track: Int): Double? {
        tracks.selectTrack(track)
        val shown = generateSequence { tracks.sampleTime.takeIf { it >= 0 }?.also { tracks.advance() } }.take(FRAMES_SEEN).sorted().toList()
        // the last ones may be shown after some that weren't read
        val sure = shown.dropLast(minOf(16, shown.size / 2))
        return if (sure.size < 2 || sure.last() == sure.first()) null else (sure.size - 1) * 1e6 / (sure.last() - sure.first())
    }

    private val MediaFormat.type get() = getString(MediaFormat.KEY_MIME).orEmpty()

    private fun MediaFormat.number(key: String): Number? = if (!containsKey(key)) null else try {
        getInteger(key)
    } catch (e: ClassCastException) {
        try {
            getLong(key)
        } catch (e: ClassCastException) {
            getFloat(key)
        }
    }

    /** The frame shown at `at` seconds, or in a video that has none there the one nearest that needs no other. */
    private fun frame(reader: MediaMetadataRetriever, at: Double, max: Int): Bitmap {
        val micros = (at * 1e6).toLong()
        val seen = reader.at(micros, MediaMetadataRetriever.OPTION_CLOSEST) ?: reader.at(micros, MediaMetadataRetriever.OPTION_CLOSEST_SYNC) ?: reader.at(0, MediaMetadataRetriever.OPTION_NEXT_SYNC) ?: throw IllegalArgumentException("no frame can be decoded")
        return plain(halved(seen, max))
    }

    private fun MediaMetadataRetriever.at(micros: Long, option: Int): Bitmap? =
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.R) getFrameAtTime(micros, option, MediaMetadataRetriever.BitmapParams().apply { preferredConfig = Bitmap.Config.ARGB_8888 }) else getFrameAtTime(micros, option)

    /** A picture turned as its file says, no larger than `max`; as `pixels` in the colours every screen has, and for the engine to bring to its size. */
    private fun picture(file: File, max: Int, pixels: Boolean): Bitmap {
        var held = 0
        try {
            val seen = ImageDecoder.decodeBitmap(ImageDecoder.createSource(file)) { decoder, info, _ ->
                // of one far larger than wanted only some pixels are read
                var skip = 1
                while (longer(info.size) / (skip + 1) >= max * 2 && area(info.size, skip) > MEGAPIXELS / 4 || area(info.size, skip) > MEGAPIXELS) skip++
                held = area(info.size, skip).coerceIn(1, MEGAPIXELS)
                memory.acquireUninterruptibly(held)
                decoder.setTargetSampleSize(skip)
                decoder.allocator = ImageDecoder.ALLOCATOR_SOFTWARE
                if (pixels) decoder.setTargetColorSpace(ColorSpace.get(ColorSpace.Named.SRGB))
            }
            return if (pixels) plain(halved(seen, max)) else fitted(seen, max)
        } finally {
            memory.release(held)
        }
    }

    private fun longer(size: Size) = maxOf(size.width, size.height)

    /** In megapixels, when one of `skip` in each direction is read. */
    private fun area(size: Size, skip: Int) = (size.width.toLong() * size.height / skip / skip / 1_000_000).toInt()

    /** Halved while that leaves `max`. A step looks at four pixels alone, so a longer one would leave some out. */
    private fun halved(from: Bitmap, max: Int): Bitmap {
        var seen = from
        while (maxOf(seen.width, seen.height) >= max * 2) seen = scaled(seen, 0.5)
        return seen
    }

    private fun fitted(from: Bitmap, max: Int): Bitmap {
        val seen = halved(from, max)
        val long = maxOf(seen.width, seen.height)
        return if (long > max) scaled(seen, max.toDouble() / long) else seen
    }

    private fun scaled(from: Bitmap, by: Double): Bitmap {
        val less = Bitmap.createScaledBitmap(from, maxOf(1, Math.round(from.width * by).toInt()), maxOf(1, Math.round(from.height * by).toInt()), true)
        from.recycle()
        return less
    }

    /** Four bytes a pixel, as `Answer.picture` sends them. */
    private fun plain(from: Bitmap): Bitmap = if (from.config == Bitmap.Config.ARGB_8888) from else from.copy(Bitmap.Config.ARGB_8888, false)

    private fun isSeenThrough(picture: Bitmap): Boolean {
        val row = IntArray(picture.width)
        return (0 until picture.height).any { y ->
            picture.getPixels(row, 0, row.size, 0, y, row.size, 1)
            row.any { it ushr 24 < 250 }
        }
    }

    /** The first sound in it, decoded, all channels after each other. */
    private fun sound(file: File, seconds: Int, out: Answer) {
        val tracks = MediaExtractor()
        var decoder: MediaCodec? = null
        try {
            tracks.setDataSource(file.path)
            val track = (0 until tracks.trackCount).firstOrNull { tracks.getTrackFormat(it).type.startsWith("audio/") } ?: throw IllegalArgumentException("there is no sound in it")
            val format = tracks.getTrackFormat(track)
            tracks.selectTrack(track)
            // Android opens WAV and FLAC as samples, in pieces too small for a decoder that would only pass them on
            if (format.type == "audio/raw" && format.number(MediaFormat.KEY_PCM_ENCODING) == AudioFormat.ENCODING_PCM_16BIT) {
                out.say(heard(format))
                val pieces = ByteBuffer.allocateDirect(PIECES)
                var held = 0
                while (true) {
                    val size = tracks.readSampleData(pieces, held)
                    val last = size < 0 || tracks.sampleTime / 1_000_000 >= seconds
                    if (size > 0) held += size
                    if (last || held > PIECES / 2) {
                        out.part(pieces.apply { position(0).limit(held) })
                        held = 0
                    }
                    if (last) return
                    tracks.advance()
                }
            }
            format.setInteger(MediaFormat.KEY_PCM_ENCODING, AudioFormat.ENCODING_PCM_16BIT)
            decoder = MediaCodec.createDecoderByType(format.type)
            decoder.configure(format, null, null, 0)
            decoder.start()
            val info = MediaCodec.BufferInfo()
            var given = false
            var told = false
            while (true) {
                while (!given) {
                    val at = decoder.dequeueInputBuffer(0)
                    if (at < 0) break
                    val size = tracks.readSampleData(decoder.getInputBuffer(at)!!, 0)
                    given = size < 0 || tracks.sampleTime / 1_000_000 >= seconds
                    if (given) decoder.queueInputBuffer(at, 0, 0, 0, MediaCodec.BUFFER_FLAG_END_OF_STREAM) else decoder.queueInputBuffer(at, 0, size, tracks.sampleTime, 0)
                    tracks.advance()
                }
                val at = decoder.dequeueOutputBuffer(info, WAIT_US)
                if (at < 0) continue
                if (!told) {
                    val made = decoder.getOutputFormat(at)
                    if ((made.number(MediaFormat.KEY_PCM_ENCODING) ?: AudioFormat.ENCODING_PCM_16BIT) != AudioFormat.ENCODING_PCM_16BIT) throw IllegalArgumentException("its samples are of another kind")
                    out.say(heard(made))
                    told = true
                }
                if (info.size > 0) out.part(decoder.getOutputBuffer(at)!!.apply { position(info.offset).limit(info.offset + info.size) })
                decoder.releaseOutputBuffer(at, false)
                if (info.flags and MediaCodec.BUFFER_FLAG_END_OF_STREAM != 0) return
            }
        } finally {
            decoder?.release()
            tracks.release()
        }
    }

    private fun heard(format: MediaFormat) = JSONObject().put("rate", format.getInteger(MediaFormat.KEY_SAMPLE_RATE)).put("channels", format.getInteger(MediaFormat.KEY_CHANNEL_COUNT))

    /** Parts with their lengths before them and an empty one at the end. */
    private class Answer(private val to: FileChannel) {
        private var said = false

        fun part(bytes: ByteBuffer) {
            if (!bytes.hasRemaining()) return
            write(ByteBuffer.allocate(4).apply { putInt(bytes.remaining()).flip() })
            write(bytes)
        }

        fun say(what: JSONObject) {
            said = true
            part(ByteBuffer.wrap(what.toString().toByteArray()))
        }

        fun picture(seen: Bitmap) {
            val bytes = ByteBuffer.allocateDirect(8 + seen.width * 4 * seen.height)
            bytes.putInt(seen.width).putInt(seen.height)
            seen.copyPixelsToBuffer(bytes)
            seen.recycle()
            part(bytes.apply { flip() })
        }

        fun stream() = object : OutputStream() {
            override fun write(byte: Int) = write(byteArrayOf(byte.toByte()), 0, 1)

            override fun write(bytes: ByteArray, offset: Int, length: Int) = part(ByteBuffer.wrap(bytes, offset, length))
        }

        fun end() = write(ByteBuffer.allocate(4))

        /** What was sent before stands. */
        fun fail(why: String) = try {
            if (!said) say(JSONObject().put("error", why))
            end()
        } catch (e: IOException) {
        }

        private fun write(bytes: ByteBuffer) {
            while (bytes.hasRemaining()) to.write(bytes)
        }
    }

    private companion object {
        /** Where a video's thumbnail is taken, in seconds; in a shorter one a quarter of the way in (`core/media/mod.rs`). */
        const val SHOWN_AT = 1.5
        /** How large pictures may be together while they are decoded. */
        const val MEGAPIXELS = 64
        const val QUALITY = 90
        const val WAIT_US = 10_000L
        const val FRAMES_SEEN = 256
        const val PIECES = 1 shl 19
        const val BACK = 5
    }
}
