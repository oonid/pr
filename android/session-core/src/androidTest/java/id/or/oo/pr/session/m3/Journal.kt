package id.or.oo.pr.session.m3

import android.content.Context
import org.json.JSONArray
import org.json.JSONObject
import java.io.File

class Journal(private val file: File) {

    @Synchronized
    fun write(event: String, fields: Map<String, Any?> = emptyMap()) {
        val json = JSONObject()
        json.put("event", event)
        for ((key, value) in fields) json.put(key, wrap(value))
        json.put("t", System.currentTimeMillis())
        file.parentFile?.mkdirs()
        file.appendText(json.toString() + "\n")
    }

    private fun wrap(value: Any?): Any = when (value) {
        null -> JSONObject.NULL
        is Map<*, *> -> JSONObject().apply { value.forEach { (k, v) -> put(k.toString(), wrap(v)) } }
        is Collection<*> -> JSONArray().apply { value.forEach { put(wrap(it)) } }
        else -> value
    }

    companion object {
        fun of(context: Context) = Journal(File(context.filesDir, "m3/journal.jsonl"))
    }
}
