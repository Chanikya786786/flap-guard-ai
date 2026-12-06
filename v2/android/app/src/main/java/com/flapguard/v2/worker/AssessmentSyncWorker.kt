package com.flapguard.v2.worker

import android.content.Context
import androidx.work.BackoffPolicy
import androidx.work.Constraints
import androidx.work.CoroutineWorker
import androidx.work.ExistingWorkPolicy
import androidx.work.NetworkType
import androidx.work.OneTimeWorkRequestBuilder
import androidx.work.WorkManager
import androidx.work.WorkerParameters
import com.flapguard.v2.FlapGuardApp
import retrofit2.HttpException
import java.util.concurrent.TimeUnit

class AssessmentSyncWorker(
    appContext: Context,
    params: WorkerParameters,
) : CoroutineWorker(appContext, params) {

    override suspend fun doWork(): Result {
        val app = applicationContext as? FlapGuardApp ?: return Result.failure()
        if (!app.vault.hasSavedSession()) return Result.success()

        val items = app.encryptedStore.listPendingOutbox()
        if (items.isEmpty()) return Result.success()

        val api = app.currentApi()
        var needsRetry = false
        for (item in items) {
            try {
                api.recordAssessment(item.patientId, item.payload)
                app.encryptedStore.deleteOutboxItem(item.id)
            } catch (http: HttpException) {
                if (http.code() in 400..499 && http.code() != 401 && http.code() != 429) {
                    app.encryptedStore.deleteOutboxItem(item.id)
                } else {
                    app.encryptedStore.incrementRetry(item.id)
                    needsRetry = true
                }
            } catch (_: Exception) {
                app.encryptedStore.incrementRetry(item.id)
                needsRetry = true
            }
        }
        return if (needsRetry) Result.retry() else Result.success()
    }

    companion object {
        private const val UNIQUE_WORK_NAME = "flapguard_v2_assessment_sync"

        fun enqueue(context: Context) {
            val req = OneTimeWorkRequestBuilder<AssessmentSyncWorker>()
                .setConstraints(
                    Constraints.Builder()
                        .setRequiredNetworkType(NetworkType.CONNECTED)
                        .build()
                )
                .setBackoffCriteria(BackoffPolicy.EXPONENTIAL, 15, TimeUnit.SECONDS)
                .build()
            WorkManager.getInstance(context.applicationContext)
                .enqueueUniqueWork(UNIQUE_WORK_NAME, ExistingWorkPolicy.REPLACE, req)
        }
    }
}
