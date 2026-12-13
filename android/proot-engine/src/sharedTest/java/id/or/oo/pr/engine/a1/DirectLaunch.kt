package id.or.oo.pr.engine.a1

import java.io.File

enum class BindSet(val label: String) {
    NONE("none"),
    DEV("dev"),
    PROC("proc"),
    TMP("tmp"),
    SYS("sys"),
}

data class LaunchSpec(
    val rootfs: File,
    val argv: List<String>,
    val cwd: String = "/",
    val env: Map<String, String> = emptyMap(),
    val binds: BindSet = BindSet.NONE,
    val sysvipc: Boolean = false,
)

data class ProotHostPaths(val nativeLibDir: File, val tmpDir: File)

fun bindRows(set: BindSet, rootfs: File): List<String> = TODO()

fun directArgv(spec: LaunchSpec, host: ProotHostPaths): List<String> = TODO()

fun directEnv(spec: LaunchSpec, host: ProotHostPaths): Map<String, String> = TODO()
