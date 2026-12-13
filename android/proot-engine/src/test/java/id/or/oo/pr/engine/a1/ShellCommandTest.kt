package id.or.oo.pr.engine.a1

import org.junit.Assert.assertEquals
import org.junit.Test

class ShellCommandTest {

    @Test
    fun theCommandChangesDirectoryExportsTheEnvThenExecsTheArgv() {
        assertEquals(
            "cd '/data' && export PATH='/usr/bin:/bin' LANG='C.UTF-8' && exec 'python3' '-c' 'print(1)'",
            shellCommand(listOf("python3", "-c", "print(1)"), "/data", linkedMapOf("PATH" to "/usr/bin:/bin", "LANG" to "C.UTF-8")),
        )
    }

    @Test
    fun anEmptyEnvExportsNothing() {
        assertEquals("cd '/' && exec '/bin/busybox' 'false'", shellCommand(listOf("/bin/busybox", "false"), "/", emptyMap()))
    }

    @Test
    fun singleQuotesAndShellCharactersStayLiteral() {
        assertEquals("'it'\\''s \$HOME; `x` \"y\"\t'", shellQuote("it's \$HOME; `x` \"y\"\t"))
        assertEquals("''", shellQuote(""))
    }
}
