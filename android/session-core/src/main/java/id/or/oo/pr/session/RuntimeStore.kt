package id.or.oo.pr.session

import java.io.File
import java.io.FileOutputStream
import java.io.IOException

class RuntimeStore(private val root: File) {

    fun write(record: RuntimeRecord) {
        val dir = dir(record.alias)
        require(INSTANCE.matches(record.instance)) { "not an instance id: ${record.instance}" }
        dir.mkdirs()
        val target = File(dir, "${record.instance}.json")
        val temporary = File(dir, "${record.instance}.json.tmp")
        FileOutputStream(temporary).use { out ->
            out.write(RuntimeRecordJson.encode(record).toByteArray())
            out.fd.sync()
        }
        if (!temporary.renameTo(target)) {
            temporary.delete()
            throw IOException("cannot replace $target")
        }
    }

    fun records(alias: String): List<RuntimeRecord> =
        dir(alias).listFiles().orEmpty()
            .filter { it.isFile && RECORD.matches(it.name) }
            .mapNotNull { file ->
                runCatching { file.readText() }.getOrNull()
                    ?.let(RuntimeRecordJson::decode)
                    ?.takeIf { it.alias == alias && "${it.instance}.json" == file.name }
            }
            .sortedWith(compareBy<RuntimeRecord> { it.generation }.thenBy { it.requestedAt })

    fun aliases(): List<String> =
        root.listFiles().orEmpty()
            .filter { it.isDirectory && validAlias(it.name) && records(it.name).isNotEmpty() }
            .map { it.name }
            .sorted()

    fun logFile(alias: String, instance: String): File = File(dir(alias), "$instance.log")

    fun nextGeneration(alias: String): Long = (records(alias).maxOfOrNull { it.generation } ?: 0L) + 1

    fun prune(alias: String, keepEnded: Int = KEEP_ENDED) {
        val dir = dir(alias)
        records(alias)
            .filter { it.observation == Observation.ENDED }
            .groupBy { it.role }
            .values
            .flatMap { ended ->
                ended.sortedWith(compareByDescending<RuntimeRecord> { it.generation }.thenByDescending { it.requestedAt }).drop(keepEnded)
            }
            .forEach { record ->
                dir.listFiles().orEmpty()
                    .filter { it.name == "${record.instance}.json" || it.name.startsWith("${record.instance}.log") }
                    .forEach { it.delete() }
            }
    }

    private fun dir(alias: String): File {
        require(validAlias(alias)) { "not a container name: $alias" }
        return File(root, alias)
    }

    companion object {
        const val KEEP_ENDED = 3
        private val INSTANCE = Regex("[0-9a-f]{32}")
        private val RECORD = Regex("[0-9a-f]{32}\\.json")

        internal fun validAlias(name: String): Boolean {
            fun alphanumeric(c: Char) = c in 'a'..'z' || c in 'A'..'Z' || c in '0'..'9'
            return name.firstOrNull()?.let(::alphanumeric) == true &&
                !name.contains("..") &&
                name.all { alphanumeric(it) || it in "_.+-" }
        }
    }
}
