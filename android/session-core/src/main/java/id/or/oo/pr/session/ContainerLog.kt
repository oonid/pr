package id.or.oo.pr.session

import java.io.File

class ContainerLog(private val file: File, private val limit: Long = LIMIT, private val tailLimit: Int = TAIL) {

    val dropped: Long get() = TODO()

    fun write(bytes: ByteArray, offset: Int, length: Int) {
        TODO()
    }

    fun tail(): String = TODO()

    fun lastLine(): String? = TODO()

    fun close() {
        TODO()
    }

    companion object {
        const val LIMIT = 1L shl 20
        const val TAIL = 4096
    }
}
