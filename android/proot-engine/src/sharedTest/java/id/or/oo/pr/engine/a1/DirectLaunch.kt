package id.or.oo.pr.engine.a1

import java.io.File

enum class BindSet(val label: String) {
    NONE("none"),
    DEV("dev"),
    L2S("l2s"),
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
    val extraBinds: List<String> = emptyList(),
)

data class ProotHostPaths(val nativeLibDir: File, val tmpDir: File)

const val KERNEL_RELEASE = "6.17.0-pr"

private fun rowsOf(set: BindSet, rootfs: File): List<String> = when (set) {
    BindSet.NONE -> emptyList()
    BindSet.DEV -> listOf("/dev/null", "/dev/zero", "/dev/urandom", "/dev/urandom:/dev/random")
    BindSet.PROC -> listOf("/proc", "/proc/self/fd:/dev/fd")
    BindSet.TMP -> listOf("${File(rootfs, "tmp").path}:/dev/shm")
    BindSet.SYS -> listOf("/sys")
    BindSet.L2S -> File(rootfs, ".l2s").let { if (it.exists()) l2sRows(it.path) else emptyList() }
}

private const val USER_0 = "/data/user/0/"
private const val DATA_DATA = "/data/data/"

fun l2sRows(store: String): List<String> {
    val other = when {
        store.startsWith(USER_0) -> DATA_DATA + store.removePrefix(USER_0)
        store.startsWith(DATA_DATA) -> USER_0 + store.removePrefix(DATA_DATA)
        else -> null
    }
    return listOfNotNull(store, other?.let { "$it:$store" })
}

fun bindLabel(spec: LaunchSpec): String =
    if (spec.extraBinds.isNotEmpty()) spec.binds.label else spec.binds.label + "+" + spec.extraBinds.joinToString(",")

fun bindRows(set: BindSet, rootfs: File): List<String> =
    BindSet.entries.filter { it.ordinal <= set.ordinal }.flatMap { rowsOf(it, rootfs) }

fun directArgv(spec: LaunchSpec, host: ProotHostPaths): List<String> = buildList {
    add(File(host.nativeLibDir, "libproot.so").path)
    add("--rootfs=${spec.rootfs.path}")
    add("--cwd=${spec.cwd}")
    add("--change-id=0:0")
    add("--kernel-release=$KERNEL_RELEASE")
    add("--link2symlink")
    add("--kill-on-exit")
    add("-L")
    bindRows(spec.binds, spec.rootfs).forEach { add("--bind=$it") }
    if (spec.sysvipc) add("--sysvipc")
    spec.extraBinds.forEach { add("--bind=$it") }
    addAll(spec.argv)
}

fun directEnv(spec: LaunchSpec, host: ProotHostPaths): Map<String, String> = buildMap {
    putAll(spec.env)
    put("PROOT_NO_SECCOMP", "1")
    put("PROOT_LOADER", File(host.nativeLibDir, "libproot-loader.so").path)
    put("PROOT_TMP_DIR", host.tmpDir.path)
    val l2s = File(spec.rootfs, ".l2s")
    if (l2s.isDirectory) put("PROOT_L2S_DIR", l2s.path)
}
