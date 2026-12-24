package com.flapguard.v3.storage

import android.content.Context
import androidx.datastore.core.CorruptionException
import androidx.datastore.core.DataStore
import androidx.datastore.core.DataStoreFactory
import androidx.datastore.core.InterProcessCoordinator
import androidx.datastore.core.ReadScope
import androidx.datastore.core.Serializer
import androidx.datastore.core.Storage
import androidx.datastore.core.StorageConnection
import androidx.datastore.core.WriteScope
import androidx.datastore.core.createSingleProcessCoordinator
import com.google.crypto.tink.Aead
import com.google.crypto.tink.KeyTemplates
import com.google.crypto.tink.KeysetHandle
import com.google.crypto.tink.RegistryConfiguration
import com.google.crypto.tink.aead.AeadConfig
import com.google.crypto.tink.aead.PredefinedAeadParameters
import com.google.crypto.tink.integration.android.AndroidKeysetManager
import java.io.File
import java.io.FileInputStream
import java.io.FileOutputStream
import java.io.InputStream
import java.io.OutputStream
import java.nio.charset.StandardCharsets
import java.nio.file.Files
import java.nio.file.StandardCopyOption
import java.security.GeneralSecurityException
import kotlinx.coroutines.flow.Flow
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.sync.withLock

private val OUTBOX_AAD = "flapguard-v3-encrypted-outbox-v1".toByteArray(StandardCharsets.UTF_8)

/**
 * Jetpack DataStore `Serializer` encrypting the offline bedside outbox with Google Tink
 * AES-256-GCM AEAD. Any 1-byte tamper on disk fails closed with `CorruptionException`.
 */
class TinkOutboxSerializer(
    private val aead: Aead,
) : Serializer<List<QueuedAssessment>> {
    override val defaultValue: List<QueuedAssessment> = emptyList()

    override suspend fun readFrom(input: InputStream): List<QueuedAssessment> {
        val ciphertext = input.readBytes()
        if (ciphertext.isEmpty()) return emptyList()
        return try {
            val plaintext = aead.decrypt(ciphertext, OUTBOX_AAD)
            ClinicalJson.decodeOutboxList(String(plaintext, StandardCharsets.UTF_8))
        } catch (e: GeneralSecurityException) {
            throw CorruptionException("Encrypted clinical outbox failed AES-256-GCM authentication", e)
        } catch (e: Exception) {
            throw CorruptionException("Encrypted clinical outbox payload corrupted", e)
        }
    }

    override suspend fun writeTo(t: List<QueuedAssessment>, output: OutputStream) {
        val plaintext = ClinicalJson.encodeOutboxList(t).toByteArray(StandardCharsets.UTF_8)
        val ciphertext = aead.encrypt(plaintext, OUTBOX_AAD)
        output.write(ciphertext)
    }
}

/**
 * Atomic NIO.2 `Storage<T>` backed by `fsync` + `Files.move(..., REPLACE_EXISTING)`.
 * Works identically on Android API 26+, Linux, and Windows NTFS JVM tests (avoiding
 * AndroidX FileStorage's `File.renameTo` failure when `Build.VERSION.SDK_INT == 0`).
 */
class AtomicNioFileStorage<T>(
    private val file: File,
    private val serializer: Serializer<T>,
) : Storage<T> {
    override fun createConnection(): StorageConnection<T> =
        AtomicNioConnection(file, serializer)
}

private class AtomicNioConnection<T>(
    private val file: File,
    private val serializer: Serializer<T>,
) : StorageConnection<T> {
    private val txMutex = Mutex()
    override val coordinator: InterProcessCoordinator = createSingleProcessCoordinator(file)

    override suspend fun <R> readScope(block: suspend ReadScope<T>.(locked: Boolean) -> R): R {
        val locked = txMutex.tryLock()
        return try {
            val scope = object : ReadScope<T> {
                override suspend fun readData(): T {
                    if (!file.exists()) return serializer.defaultValue
                    return FileInputStream(file).use { ins -> serializer.readFrom(ins) }
                }

                override fun close() {}
            }
            scope.block(locked)
        } finally {
            if (locked) txMutex.unlock()
        }
    }

    override suspend fun writeScope(block: suspend WriteScope<T>.() -> Unit) {
        txMutex.withLock {
            val scope = object : WriteScope<T> {
                override suspend fun readData(): T {
                    if (!file.exists()) return serializer.defaultValue
                    return FileInputStream(file).use { ins -> serializer.readFrom(ins) }
                }

                override suspend fun writeData(value: T) {
                    file.parentFile?.mkdirs()
                    val tmp = File(file.parentFile, "${file.name}.tmp")
                    FileOutputStream(tmp).use { fos ->
                        serializer.writeTo(value, fos)
                        fos.flush()
                        fos.fd.sync()
                    }
                    Files.move(tmp.toPath(), file.toPath(), StandardCopyOption.REPLACE_EXISTING)
                }

                override fun close() {}
            }
            scope.block()
        }
    }

    override fun close() {}
}

class EncryptedClinicalOutbox(
    private val dataStore: DataStore<List<QueuedAssessment>>,
) {
    val itemsFlow: Flow<List<QueuedAssessment>> = dataStore.data

    suspend fun list(): List<QueuedAssessment> = dataStore.data.first()

    suspend fun enqueue(
        patientId: String,
        actorId: String,
        hoursPostOp: Double,
        flapTempC: Double?,
        controlTempC: Double?,
        tissueSpo2Pct: Double?,
        dopplerFlowCms: Double?,
        rppgFeatures: List<Float>? = null,
        audioFeatures: List<Float>? = null,
        flapImageB64: String? = null,
        controlImageB64: String? = null,
    ): QueuedAssessment {
        val item = QueuedAssessment(
            idempotencyKey = UuidV7.generate(),
            queuedAtEpochMs = System.currentTimeMillis(),
            patientId = patientId,
            actorId = actorId,
            hoursPostOp = hoursPostOp,
            flapTempC = flapTempC,
            controlTempC = controlTempC,
            tissueSpo2Pct = tissueSpo2Pct,
            dopplerFlowCms = dopplerFlowCms,
            rppgFeatures = rppgFeatures,
            audioFeatures = audioFeatures,
            flapImageB64 = flapImageB64,
            controlImageB64 = controlImageB64,
        )
        dataStore.updateData { current -> current + item }
        return item
    }

    suspend fun removeByKey(idempotencyKey: String) {
        dataStore.updateData { current -> current.filterNot { it.idempotencyKey == idempotencyKey } }
    }

    suspend fun flush(sender: suspend (QueuedAssessment) -> Boolean): Pair<Int, Int> {
        val snapshot = list()
        var synced = 0
        for (item in snapshot) {
            if (sender(item)) {
                removeByKey(item.idempotencyKey)
                synced += 1
            } else {
                break
            }
        }
        return synced to list().size
    }

    companion object {
        private const val KEYSET_NAME = "flapguard_v3_outbox_keyset"
        private const val PREF_FILE_NAME = "flapguard_v3_tink_keyset_prefs"
        private const val MASTER_KEY_URI = "android-keystore://flapguard_v3_master_key"

        @Volatile
        private var tinkInitialized = false

        @Synchronized
        fun ensureTinkRegistered() {
            if (!tinkInitialized) {
                AeadConfig.register()
                tinkInitialized = true
            }
        }

        /** Production Android factory backed by Android Keystore hardware-protected KEK. */
        fun openAndroid(context: Context): EncryptedClinicalOutbox {
            ensureTinkRegistered()
            val handle = AndroidKeysetManager.Builder()
                .withSharedPref(context.applicationContext, KEYSET_NAME, PREF_FILE_NAME)
                .withKeyTemplate(KeyTemplates.get("AES256_GCM"))
                .withMasterKeyUri(MASTER_KEY_URI)
                .build()
                .keysetHandle
            val aead = handle.getPrimitive(RegistryConfiguration.get(), Aead::class.java)
            val file = File(context.applicationContext.filesDir, "datastore/flapguard_outbox.enc")
            file.parentFile?.mkdirs()
            return openWithAead(file, aead)
        }

        /** Cross-platform factory using atomic NIO.2 DataStore Storage + Tink AES-256-GCM AEAD. */
        fun openWithAead(storageFile: File, aead: Aead): EncryptedClinicalOutbox {
            ensureTinkRegistered()
            storageFile.parentFile?.mkdirs()
            val store = DataStoreFactory.create(
                storage = AtomicNioFileStorage(storageFile, TinkOutboxSerializer(aead)),
            )
            return EncryptedClinicalOutbox(store)
        }

        fun createInMemoryTestAead(): Aead {
            ensureTinkRegistered()
            val handle = KeysetHandle.newBuilder()
                .addEntry(
                    KeysetHandle.generateEntryFromParameters(PredefinedAeadParameters.AES256_GCM)
                        .withRandomId()
                        .makePrimary(),
                )
                .build()
            return handle.getPrimitive(RegistryConfiguration.get(), Aead::class.java)
        }
    }
}
