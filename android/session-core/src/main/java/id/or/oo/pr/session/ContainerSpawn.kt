package id.or.oo.pr.session

import id.or.oo.pr.engine.ProotHost

internal fun spawnProcess(cmd: List<String>, env: Map<String, String>): ContainerProcess = TODO()

internal fun prCliSpawner(
    host: ProotHost,
    start: (List<String>, Map<String, String>) -> ContainerProcess = ::spawnProcess,
): (List<String>) -> ContainerProcess = TODO()
