package com.flapguard.v2

import android.os.Bundle
import android.view.WindowManager
import androidx.activity.compose.setContent
import androidx.activity.enableEdgeToEdge
import androidx.activity.viewModels
import androidx.biometric.BiometricManager
import androidx.biometric.BiometricPrompt
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.core.content.ContextCompat
import androidx.core.view.WindowCompat
import androidx.fragment.app.FragmentActivity
import com.flapguard.v2.ui.FlapGuardRoot
import com.flapguard.v2.ui.MainViewModel

class MainActivity : FragmentActivity() {

    private val vm: MainViewModel by viewModels()

    override fun onCreate(savedInstanceState: Bundle?) {
        enableEdgeToEdge()
        super.onCreate(savedInstanceState)

        val app = application as FlapGuardApp

        setContent {
            val uiState by vm.state.collectAsState()
            val isLocked by app.appLock.isLocked.collectAsState()

            LaunchedEffect(uiState.darkTheme) {
                val controller = WindowCompat.getInsetsController(window, window.decorView)
                controller.isAppearanceLightStatusBars = !uiState.darkTheme
                controller.isAppearanceLightNavigationBars = !uiState.darkTheme
            }

            LaunchedEffect(uiState.screenPrivacyEnabled) {
                if (uiState.screenPrivacyEnabled) {
                    window.setFlags(
                        WindowManager.LayoutParams.FLAG_SECURE,
                        WindowManager.LayoutParams.FLAG_SECURE,
                    )
                } else {
                    window.clearFlags(WindowManager.LayoutParams.FLAG_SECURE)
                }
            }

            LaunchedEffect(isLocked) {
                if (isLocked && uiState.user != null) {
                    launchBiometricUnlock()
                }
            }

            FlapGuardRoot(
                vm = vm,
                isAppLocked = isLocked,
                onRequestUnlock = { launchBiometricUnlock() },
            )
        }
    }

    private fun launchBiometricUnlock() {
        val app = application as FlapGuardApp
        if (!app.appLock.tryBeginUnlockPrompt()) return

        val authenticators = BiometricManager.Authenticators.BIOMETRIC_STRONG or
            BiometricManager.Authenticators.BIOMETRIC_WEAK or
            BiometricManager.Authenticators.DEVICE_CREDENTIAL

        val canAuth = BiometricManager.from(this).canAuthenticate(authenticators)
        if (canAuth != BiometricManager.BIOMETRIC_SUCCESS) {
            app.appLock.onUnlockSucceeded()
            return
        }

        val prompt = BiometricPrompt(
            this,
            ContextCompat.getMainExecutor(this),
            object : BiometricPrompt.AuthenticationCallback() {
                override fun onAuthenticationSucceeded(result: BiometricPrompt.AuthenticationResult) {
                    app.appLock.onUnlockSucceeded()
                }

                override fun onAuthenticationError(errorCode: Int, errString: CharSequence) {
                    app.appLock.onUnlockCancelledOrFailed()
                }
            }
        )

        val info = BiometricPrompt.PromptInfo.Builder()
            .setTitle("Unlock FlapGuard")
            .setSubtitle("Verify your identity to access patient data")
            .setAllowedAuthenticators(authenticators)
            .build()

        prompt.authenticate(info)
    }
}
