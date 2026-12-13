package id.or.oo.pr.engine.a1

fun shellQuote(text: String): String = "'" + text.replace("'", "'\\''") + "'"

fun shellCommand(argv: List<String>, cwd: String, env: Map<String, String>): String {
    val export = if (env.isEmpty()) "" else
        "export " + env.entries.joinToString(" ") { "${it.key}=${shellQuote(it.value)}" } + " && "
    return "cd ${shellQuote(cwd)} && ${export}exec ${argv.joinToString(" ") { shellQuote(it) }}"
}
