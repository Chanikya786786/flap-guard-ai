package com.flapguard.v2.security

import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow

class AppLockStateMachine {
    private val _isLocked = MutableStateFlow(false)
    val isLocked: StateFlow<Boolean> = _isLocked.asStateFlow()

    @Volatile
    private var isPromptInFlight: Boolean = false

    fun onProcessBackgrounded(appLockEnabled: Boolean, hasActiveSession: Boolean) {
        isPromptInFlight = false
        if (appLockEnabled && hasActiveSession) {
            _isLocked.value = true
        }
    }

    fun lockNowIfEnabled(appLockEnabled: Boolean, hasActiveSession: Boolean) {
        if (appLockEnabled && hasActiveSession) {
            _isLocked.value = true
        }
    }

    fun tryBeginUnlockPrompt(): Boolean {
        if (!_isLocked.value || isPromptInFlight) return false
        isPromptInFlight = true
        return true
    }

    fun onUnlockSucceeded() {
        isPromptInFlight = false
        _isLocked.value = false
    }

    fun onUnlockCancelledOrFailed() {
        isPromptInFlight = false
    }

    fun onSignedOut() {
        isPromptInFlight = false
        _isLocked.value = false
    }
}
