package id.or.oo.pr.session

import java.io.File

class RuntimeStore(private val root: File) {

    fun write(record: RuntimeRecord): Unit = TODO()

    fun records(alias: String): List<RuntimeRecord> = TODO()

    fun aliases(): List<String> = TODO()

    fun nextGeneration(alias: String): Long = TODO()

    fun prune(alias: String, keepEnded: Int = KEEP_ENDED): Unit = TODO()

    companion object {
        const val KEEP_ENDED = 3
    }
}
