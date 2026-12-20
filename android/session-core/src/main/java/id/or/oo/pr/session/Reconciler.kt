package| record.app == self|id.or.oo.pr.session

sealed interface Reconciled {
    val record: RuntimeRecord

    data class Interrupted(override val record: RuntimeRecord) : Reconciled
    data class Unresolved(override val record: RuntimeRecord) : Reconciled
}

class Reconciler(
    private val store: RuntimeStore,
    private val proc: ProcFs,
    private val self: ProcessIdentity,
    private val uid: Int,
    private val bootId: () -> String?,
    private val appExits: () -> List<ExitContext.AppExit>,
    private val clock: () -> Long,
) {
    fun reconcile(): List<Reconciled> {
        val boot = bootId()
        val exits by lazy { appExits() }
        val results = mutableListOf<Reconciled>()
        for (alias in store.aliases()) {
            for (record in store.records(alias)) {
                if (record.observation == Observation.ENDED || record.app == self) continue
                results += when {
                    boot != null && record.bootId != null && record.bootId != boot -> interrupt(record, ExitContext.Reboot)
                    survives(record) -> Reconciled.Unresolved(record)
                    else -> interrupt(record, exits.filter { it.pid == record.app.pid && it.timestamp >= record.requestedAt }.minByOrNull { it.timestamp })
                }
            }
            store.prune(alias)
        }
        return results
    }

    private fun survives(record: RuntimeRecord): Boolean =
        listOfNotNull(record.app, record.tracer, record.main).any { observe(it, uid, proc) in SURVIVING }

    private fun interrupt(record: RuntimeRecord, context: ExitContext?): Reconciled {
        val ended = record.copy(observation = Observation.ENDED, outcome = Outcome.Interrupted(context), endedAt = clock())
        store.write(ended)
        return Reconciled.Interrupted(ended)
    }

    private companion object {
        val SURVIVING = setOf(Seen.SAME, Seen.UNKNOWN)
    }
}
