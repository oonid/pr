package id.or.oo.pr.session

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
    fun reconcile(): List<Reconciled> = TODO()
}
