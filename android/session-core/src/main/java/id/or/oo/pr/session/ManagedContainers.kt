package id.or.oo.pr.session

import kotlinx.coroutines.flow.StateFlow

interface ManagedContainers {
    val running: StateFlow<List<String>>
    suspend fun stop(alias: String, graceMs: Long? = null): StopResult
}
