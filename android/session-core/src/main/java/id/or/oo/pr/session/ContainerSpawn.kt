package id.or.oo.pr.session

import id.or.oo.pr.engine.ProotHost
import java.io.File
import java.io.IOException
import java.io.InputStream

private class JavaContainerProcess(private val process: Process, override val pid: Int) : ContainerProcess {
    override val output: InputStream get() = process.inputStream
    override fun isAlive(): Boolean = process.isAlive
    override fun waitFor(): Int = process.waitFor()
}

internal fun spawnProcess(cmd: List<String>, env: Map<String, String>): ContainerProcess {
    val builder = ProcessBuilder(cmd)
        .redirectErrorStream(false)
        .redirectInput(ProcessBuilder.Redirect.from(File("/dev/null")))
    builder.environment().putAll(env)
    val process = builder.start()
    val pid = processPid(process) ?: run {
        process.destroyForcibly()
        throw IOException("cannot read the pid of ${cmd.first()}")
    }
    return JavaContainerProcess(process, pid)
}

internal fun prCliSpawner(
    host: ProotHost,
    start: (List<String>, Map<String, String>) -> ContainerProcess = ::spawnProcess,
): (List<String>) -> ContainerProcess = { args -> start(listOf(prCliPath(host)) + args, prCliEnvironment(host)) }
