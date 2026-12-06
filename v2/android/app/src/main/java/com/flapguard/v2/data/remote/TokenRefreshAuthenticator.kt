package com.flapguard.v2.data.remote

import com.flapguard.v2.data.remote.dto.RefreshRequest
import com.flapguard.v2.data.remote.dto.TokenPairDto
import com.google.gson.Gson
import okhttp3.Authenticator
import okhttp3.MediaType.Companion.toMediaType
import okhttp3.OkHttpClient
import okhttp3.Request
import okhttp3.RequestBody.Companion.toRequestBody
import okhttp3.Response
import okhttp3.Route

interface TokenStore {
    fun getAccessToken(): String?
    fun getRefreshToken(): String?
    fun saveTokens(accessToken: String, refreshToken: String)
    fun clearTokens()
}

class TokenRefreshAuthenticator(
    private val tokenStore: TokenStore,
    private val baseUrlProvider: () -> String,
    private val refreshClient: OkHttpClient = OkHttpClient(),
    private val onSessionInvalidated: () -> Unit = {},
) : Authenticator {

    private val lock = Any()
    private val gson = Gson()
    private val jsonType = "application/json; charset=utf-8".toMediaType()

    override fun authenticate(route: Route?, response: Response): Request? {
        if (responseCount(response) >= 2) return null
        if (response.request.url.encodedPath.endsWith("/auth/refresh")) return null

        val failedBearer = response.request.header("Authorization")?.removePrefix("Bearer ")?.trim()

        synchronized(lock) {
            val currentAccess = tokenStore.getAccessToken()
            if (!currentAccess.isNullOrBlank() && currentAccess != failedBearer) {
                return response.request.newBuilder()
                    .header("Authorization", "Bearer $currentAccess")
                    .build()
            }

            val refreshToken = tokenStore.getRefreshToken()
            if (refreshToken.isNullOrBlank()) {
                tokenStore.clearTokens()
                onSessionInvalidated()
                return null
            }

            val body = gson.toJson(RefreshRequest(refreshToken = refreshToken)).toRequestBody(jsonType)
            val refreshUrl = "${baseUrlProvider().trimEnd('/')}/api/v2/auth/refresh"
            val refreshReq = Request.Builder().url(refreshUrl).post(body).build()

            return try {
                refreshClient.newCall(refreshReq).execute().use { res ->
                    if (!res.isSuccessful) {
                        tokenStore.clearTokens()
                        onSessionInvalidated()
                        return null
                    }
                    val raw = res.body?.string().orEmpty()
                    val pair = gson.fromJson(raw, TokenPairDto::class.java)
                    if (pair == null || pair.accessToken.isBlank() || pair.refreshToken.isBlank()) {
                        tokenStore.clearTokens()
                        onSessionInvalidated()
                        return null
                    }
                    tokenStore.saveTokens(pair.accessToken, pair.refreshToken)
                    response.request.newBuilder()
                        .header("Authorization", "Bearer ${pair.accessToken}")
                        .build()
                }
            } catch (_: Exception) {
                null
            }
        }
    }

    private fun responseCount(response: Response): Int {
        var count = 1
        var prior = response.priorResponse
        while (prior != null) {
            count++
            prior = prior.priorResponse
        }
        return count
    }
}
