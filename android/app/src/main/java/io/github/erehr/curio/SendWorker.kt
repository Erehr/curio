package io.github.erehr.curio

import android.content.Context
import androidx.work.BackoffPolicy
import androidx.work.Constraints
import androidx.work.ExistingWorkPolicy
import androidx.work.NetworkType
import androidx.work.OneTimeWorkRequestBuilder
import androidx.work.WorkManager
import androidx.work.Worker
import androidx.work.WorkerParameters
import java.util.concurrent.TimeUnit

/** Goes on with the files on their way when the app is closed or was ended. The engine sends them, in this process as with the window open. */
class SendWorker(context: Context, params: WorkerParameters) : Worker(context, params) {
    override fun doWork(): Result {
        LocalNetwork.tell(applicationContext)
        return if (Native.send(PATIENCE_SECONDS)) Result.success() else Result.retry()
    }

    override fun onStopped() = Native.stopWaiting()

    companion object {
        /** How long a computer that doesn't answer is waited for before Android tries again later. */
        private const val PATIENCE_SECONDS = 45
        private const val AGAIN_SECONDS = 30L

        fun plan(context: Context) {
            val work = OneTimeWorkRequestBuilder<SendWorker>()
                .setConstraints(Constraints.Builder().setRequiredNetworkType(NetworkType.CONNECTED).build())
                .setBackoffCriteria(BackoffPolicy.LINEAR, AGAIN_SECONDS, TimeUnit.SECONDS)
                .build()
            WorkManager.getInstance(context).enqueueUniqueWork("send", ExistingWorkPolicy.REPLACE, work)
        }
    }
}
