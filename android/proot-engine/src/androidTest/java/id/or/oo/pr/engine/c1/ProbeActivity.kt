package id.or.oo.pr.engine.c1

import android.app.Activity
import android.os.Bundle
import android.os.Process
import android.widget.TextView

class ProbeActivity : Activity() {

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        setContentView(TextView(this).apply { text = "C1 probe" })
        Journal.of(this).write("activity_created", mapOf("service_pid" to Process.myPid()))
    }
}
