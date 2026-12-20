package id.or.oo.pr.session.m3

import android.app.Activity
import android.os.Bundle
import android.os.Process
import android.widget.TextView

class HarnessActivity : Activity() {

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        setContentView(TextView(this).apply { text = "M3a harness" })
        Journal.of(this).write("activity_created", mapOf("pid" to Process.myPid()))
    }
}
