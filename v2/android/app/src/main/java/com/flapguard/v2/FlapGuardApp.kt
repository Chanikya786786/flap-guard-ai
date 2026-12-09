package com.flapguard.v2

import android.app.Application
import androidx.lifecycle.DefaultLifecycleObserver
import androidx.lifecycle.LifecycleOwner
import androidx.lifecycle.ProcessLifecycleOwner
import com.flapguard.v2.data.local.EncryptedClinicalStore
import com.flapguard.v2.data.remote.ApiClientFactory
import com.flapguard.v2.data.remote.FlapGuardApiService
import com.flapguard.v2.security.AppLockStateMachine
import com.flapguard.v2.security.SessionVault

class FlapGuardApp : Application() {

    lateinit var vault: SessionVault
        private set
    lateinit var encryptedStore: EncryptedClinicalStore
        private set
    val appLock = AppLockStateMachine()

    @Volatile
    private var apiService: FlapGuardApiService? = null

    @Volatile
    private var sessionInvalidatedCallback: (() -> Unit)? = null

    override fun onCreate() {
        super.onCreate()
        vault = SessionVault(this)
        encryptedStore = EncryptedClinicalStore(this, vault)

        ProcessLifecycleOwner.get().lifecycle.addObserver(object : DefaultLifecycleObserver {
            override fun onStop(owner: LifecycleOwner) {
                appLock.onProcessBackgrounded(
                    appLockEnabled = vault.isAppLockEnabled(),
                    hasActiveSession = vault.hasSavedSession(),
                )
            }
        })
    }

    fun setSessionInvalidatedListener(cb: () -> Unit) {
        sessionInvalidatedCallback = cb
    }

    fun rebuildApi() {
        apiService = ApiClientFactory.build(vault) {
            try { encryptedStore.clearAllClinicalData() } catch (_: Exception) {}
            appLock.onSignedOut()
            sessionInvalidatedCallback?.invoke()
        }
    }

    fun currentApi(): FlapGuardApiService {
        return apiService ?: synchronized(this) {
            apiService ?: ApiClientFactory.build(vault) {
                appLock.onSignedOut()
                sessionInvalidatedCallback?.invoke()
            }.also { apiService = it }
        }
    }
}
