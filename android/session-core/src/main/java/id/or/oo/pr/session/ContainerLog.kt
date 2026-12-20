package id.or.oo.pr.session

import java.io.File
import java.io.FileOutputStream
import java.io.IOException

class ContainerLog(private val file: File, private val limit: Long = LIMIT, private val tailLimit: Int = TAIL) {

    private val lock = Any()
    private var out: FileOutputStream? = null
    private var size = 0L
    private var closed = false
    private val tail = ArrayDeque<Byte>()

    @Volatile
    var dropped = 0L
        private set

    fun write(bytes: ByteArray, offset: Int, length: Int) {
        synchronized(lock) {
            if (closed) return
            for (i in offset until offset + length) {
                tail.addLast(bytes[i])
                if (tail.size > tailLimit + 1) tail.removeFirst()
            }
            try {
                if (out == null) size = file.length()
                if (size > 0 && size + length > limit) rotate()
                val stream = out ?: FileOutputStream(file, true).also { out = it }
                stream.write(bytes, offset, length)
                size += length
            } catch (e: IOException) {
                dropped += length
                closeStream()
            }
        }
    }

    fun tail(): String = synchronized(lock) { String(tail.toByteArray()) }

    fun lastLine(): String? = tail().lineSequence().map { it.trim() }.lastOrNull { it.isNotEmpty() }

    fun close() {
        synchronized(lock) {
            closed = true
            closeStream()
        }
    }

    private fun rotate() {
        closeStream()
        val previous = File(file.path + ".1")
        previous.delete()
        if (!file.renameTo(previous)) file.delete()
        size = 0
    }

    private fun closeStream() {
        runCatching { out?.close() }
        out = null
    }

    companion object {
        const val LIMIT = 1L shl 20
        const val TAIL = 4096
    }
}
