package com.flapguard.v2.security

import android.content.Context
import com.flapguard.v2.data.remote.TokenStore
import com.flapguard.v2.data.remote.dto.UserProfileDto
import com.google.gson.Gson
import java.io.File

class SessionVault(context: Context) : TokenStore {
    private val prefs = context.applicationContext.getSharedPreferences(PREFS_NAME, Context.MODE_PRIVATE)
    private val gson = Gson()

    @Volatile
    private var memoryAccessToken: String? = null

    override fun getAccessToken(): String? = memoryAccessToken

    override fun getRefreshToken(): String? = KeystoreCrypto.decryptString(prefs.getString(KEY_REFRESH_ENC, null))

    override fun saveTokens(accessToken: String, refreshToken: String) {
        memoryAccessToken = accessToken
        prefs.edit().putString(KEY_REFRESH_ENC, KeystoreCrypto.encryptString(refreshToken)).apply()
    }

    override fun clearTokens() {
        memoryAccessToken = null
        prefs.edit()
            .remove(KEY_REFRESH_ENC)
            .remove(KEY_USER_JSON_ENC)
            .apply()
    }

    fun hasSavedSession(): Boolean = !getRefreshToken().isNullOrBlank()

    fun saveUserProfile(user: UserProfileDto) {
        prefs.edit().putString(KEY_USER_JSON_ENC, KeystoreCrypto.encryptString(gson.toJson(user))).apply()
    }

    fun loadUserProfile(): UserProfileDto? {
        val raw = KeystoreCrypto.decryptString(prefs.getString(KEY_USER_JSON_ENC, null)) ?: return null
        return try {
            gson.fromJson(raw, UserProfileDto::class.java)
        } catch (_: Exception) {
            null
        }
    }

    fun getOrCreateDatabasePassphrase(): ByteArray {
        val existing = prefs.getString(KEY_DB_PASS_ENC, null)?.let { KeystoreCrypto.decryptBytes(it) }
        if (existing != null && existing.size == 32) return existing
        val fresh = KeystoreCrypto.randomBytes(32)
        prefs.edit().putString(KEY_DB_PASS_ENC, KeystoreCrypto.encryptBytes(fresh)).apply()
        return fresh
    }

    fun getServerUrl(): String =
        prefs.getString(KEY_SERVER_URL, DEFAULT_CLOUD_URL)?.trim()?.trimEnd('/') ?: DEFAULT_CLOUD_URL

    fun setServerUrl(url: String) {
        val cleaned = url.trim().trimEnd('/')
        if (cleaned.startsWith("http://") || cleaned.startsWith("https://")) {
            prefs.edit().putString(KEY_SERVER_URL, cleaned).apply()
        }
    }

    fun isAppLockEnabled(): Boolean = prefs.getBoolean(KEY_APP_LOCK, false)
    fun setAppLockEnabled(enabled: Boolean) = prefs.edit().putBoolean(KEY_APP_LOCK, enabled).apply()

    fun isScreenPrivacyEnabled(): Boolean = prefs.getBoolean(KEY_SCREEN_PRIVACY, true)
    fun setScreenPrivacyEnabled(enabled: Boolean) = prefs.edit().putBoolean(KEY_SCREEN_PRIVACY, enabled).apply()

    fun isDarkTheme(): Boolean = prefs.getBoolean(KEY_DARK_THEME, false)
    fun setDarkTheme(dark: Boolean) = prefs.edit().putBoolean(KEY_DARK_THEME, dark).apply()

    companion object {
        private const val PREFS_NAME = "flapguard_v2_vault"
        private const val KEY_REFRESH_ENC = "rt_enc"
        private const val KEY_USER_JSON_ENC = "user_enc"
        private const val KEY_DB_PASS_ENC = "db_key_enc"
        private const val KEY_SERVER_URL = "server_url"
        private const val KEY_APP_LOCK = "app_lock_enabled"
        private const val KEY_SCREEN_PRIVACY = "screen_privacy_enabled"
        private const val KEY_DARK_THEME = "dark_theme"
        const val DEFAULT_CLOUD_URL = "https://flapguard.onrender.com"
        const val DEFAULT_USB_URL = "http://127.0.0.1:8000"

        fun isLikelyRooted(): Boolean {
            val suPaths = listOf("/system/app/Superuser.apk", "/sbin/su", "/system/bin/su", "/system/xbin/su")
            return suPaths.any { File(it).exists() }
        }
    }
}
