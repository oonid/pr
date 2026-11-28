package id.or.oo.pr

import org.junit.Assert.assertEquals
import org.junit.Test

class RemovePromptTest {
    @Test
    fun idleContainerPromptHasNoSessionNote() {
        val prompt = removePrompt("Debian", sessionRunning = false)
        assertEquals("Remove Debian?", prompt.title)
        assertEquals("This deletes the container and everything in it.", prompt.text)
    }

    @Test
    fun runningContainerPromptSaysTheSessionEndsFirst() {
        val prompt = removePrompt("Debian", sessionRunning = true)
        assertEquals("Remove Debian?", prompt.title)
        assertEquals(
            "This deletes the container and everything in it. Its running session will be ended first.",
            prompt.text
        )
    }
}
