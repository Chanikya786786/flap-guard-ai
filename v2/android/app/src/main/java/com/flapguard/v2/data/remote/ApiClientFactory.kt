package com.flapguard.v2.data.remote

import com.flapguard.v2.security.SessionVault
import okhttp3.OkHttpClient
import retrofit2.Retrofit
import retrofit2.converter.gson.GsonConverterFactory
import java.util.concurrent.TimeUnit

object ApiClientFactory {
    fun build(vault: SessionVault, onSessionInvalidated: () -> Unit): FlapGuardApiService {
        val bareClient = OkHttpClient.Builder()
            .connectTimeout(12, TimeUnit.SECONDS)
            .readTimeout(20, TimeUnit.SECONDS)
            .build()

        val authedClient = OkHttpClient.Builder()
            .connectTimeout(12, TimeUnit.SECONDS)
            .readTimeout(20, TimeUnit.SECONDS)
            .addInterceptor { chain ->
                val req = chain.request()
                val token = vault.getAccessToken()
                val next = if (!token.isNullOrBlank() && req.header("Authorization") == null) {
                    req.newBuilder().header("Authorization", "Bearer $token").build()
                } else {
                    req
                }
                chain.proceed(next)
            }
            .authenticator(
                TokenRefreshAuthenticator(
                    tokenStore = vault,
                    baseUrlProvider = { vault.getServerUrl() },
                    refreshClient = bareClient,
                    onSessionInvalidated = onSessionInvalidated,
                )
            )
            .build()

        val baseUrl = vault.getServerUrl().trimEnd('/') + "/"
        return Retrofit.Builder()
            .baseUrl(baseUrl)
            .client(authedClient)
            .addConverterFactory(GsonConverterFactory.create())
            .build()
            .create(FlapGuardApiService::class.java)
    }
}
