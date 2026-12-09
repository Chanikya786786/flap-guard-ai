package com.flapguard.v2.data.local

import android.content.ContentValues
import android.content.Context
import android.database.sqlite.SQLiteDatabase
import androidx.sqlite.db.SupportSQLiteDatabase
import androidx.sqlite.db.SupportSQLiteOpenHelper
import com.flapguard.v2.data.remote.dto.AssessmentDto
import com.flapguard.v2.data.remote.dto.CreateAssessmentRequest
import com.flapguard.v2.data.remote.dto.PatientDto
import com.flapguard.v2.security.SessionVault
import com.google.gson.Gson
import net.zetetic.database.sqlcipher.SupportOpenHelperFactory
import java.util.UUID

data class PendingOutboxItem(
    val id: String,
    val patientId: String,
    val payload: CreateAssessmentRequest,
    val retryCount: Int,
    val createdAtMs: Long,
)

class EncryptedClinicalStore(context: Context, vault: SessionVault) {

    private val gson = Gson()
    private val helper: SupportSQLiteOpenHelper

    init {
        ensureSqlCipherLoaded()
        val passphrase = vault.getOrCreateDatabasePassphrase()
        val factory = SupportOpenHelperFactory(passphrase)
        val config = SupportSQLiteOpenHelper.Configuration.builder(context.applicationContext)
            .name("flapguard_v2_encrypted.db")
            .callback(object : SupportSQLiteOpenHelper.Callback(2) {
                override fun onCreate(db: SupportSQLiteDatabase) {
                    db.execSQL(
                        "CREATE TABLE cached_patients (" +
                            "id TEXT PRIMARY KEY NOT NULL, " +
                            "payload_json TEXT NOT NULL, " +
                            "updated_at_ms INTEGER NOT NULL)"
                    )
                    db.execSQL(
                        "CREATE TABLE cached_series (" +
                            "patient_id TEXT PRIMARY KEY NOT NULL, " +
                            "payload_json TEXT NOT NULL, " +
                            "updated_at_ms INTEGER NOT NULL)"
                    )
                    db.execSQL(
                        "CREATE TABLE pending_outbox (" +
                            "id TEXT PRIMARY KEY NOT NULL, " +
                            "patient_id TEXT NOT NULL, " +
                            "payload_json TEXT NOT NULL, " +
                            "retry_count INTEGER NOT NULL DEFAULT 0, " +
                            "created_at_ms INTEGER NOT NULL)"
                    )
                    db.execSQL(
                        "CREATE TABLE IF NOT EXISTS cached_kv (" +
                            "k TEXT PRIMARY KEY NOT NULL, " +
                            "payload_json TEXT NOT NULL, " +
                            "updated_at_ms INTEGER NOT NULL)"
                    )
                }

                override fun onUpgrade(db: SupportSQLiteDatabase, oldVersion: Int, newVersion: Int) {
                    db.execSQL(
                        "CREATE TABLE IF NOT EXISTS cached_kv (" +
                            "k TEXT PRIMARY KEY NOT NULL, " +
                            "payload_json TEXT NOT NULL, " +
                            "updated_at_ms INTEGER NOT NULL)"
                    )
                }
            })
            .build()
        helper = factory.create(config)
    }

    @Synchronized
    fun savePatients(patients: List<PatientDto>) {
        val db = helper.writableDatabase
        val now = System.currentTimeMillis()
        db.beginTransaction()
        try {
            db.delete("cached_patients", null, null)
            for (p in patients) {
                val cv = ContentValues().apply {
                    put("id", p.id)
                    put("payload_json", gson.toJson(p))
                    put("updated_at_ms", now)
                }
                db.insert("cached_patients", SQLiteDatabase.CONFLICT_REPLACE, cv)
            }
            db.setTransactionSuccessful()
        } finally {
            db.endTransaction()
        }
    }

    @Synchronized
    fun loadPatients(): List<PatientDto> {
        val out = mutableListOf<PatientDto>()
        helper.readableDatabase.query("SELECT payload_json FROM cached_patients").use { cur ->
            while (cur.moveToNext()) {
                try {
                    out.add(gson.fromJson(cur.getString(0), PatientDto::class.java))
                } catch (_: Exception) {
                }
            }
        }
        return out
    }

    @Synchronized
    fun saveSeries(patientId: String, series: List<AssessmentDto>) {
        val cv = ContentValues().apply {
            put("patient_id", patientId)
            put("payload_json", gson.toJson(series))
            put("updated_at_ms", System.currentTimeMillis())
        }
        helper.writableDatabase.insert("cached_series", SQLiteDatabase.CONFLICT_REPLACE, cv)
    }

    @Synchronized
    fun loadSeries(patientId: String): List<AssessmentDto> {
        helper.readableDatabase.query(
            "SELECT payload_json FROM cached_series WHERE patient_id = ?",
            arrayOf(patientId)
        ).use { cur ->
            if (cur.moveToFirst()) {
                return try {
                    gson.fromJson(cur.getString(0), Array<AssessmentDto>::class.java)?.toList().orEmpty()
                } catch (_: Exception) {
                    emptyList()
                }
            }
        }
        return emptyList()
    }

    @Synchronized
    fun enqueueAssessment(patientId: String, req: CreateAssessmentRequest): String {
        val id = UUID.randomUUID().toString()
        val cv = ContentValues().apply {
            put("id", id)
            put("patient_id", patientId)
            put("payload_json", gson.toJson(req))
            put("retry_count", 0)
            put("created_at_ms", System.currentTimeMillis())
        }
        helper.writableDatabase.insert("pending_outbox", SQLiteDatabase.CONFLICT_REPLACE, cv)
        return id
    }

    @Synchronized
    fun listPendingOutbox(): List<PendingOutboxItem> {
        val out = mutableListOf<PendingOutboxItem>()
        helper.readableDatabase.query(
            "SELECT id, patient_id, payload_json, retry_count, created_at_ms FROM pending_outbox ORDER BY created_at_ms ASC"
        ).use { cur ->
            while (cur.moveToNext()) {
                try {
                    out.add(
                        PendingOutboxItem(
                            id = cur.getString(0),
                            patientId = cur.getString(1),
                            payload = gson.fromJson(cur.getString(2), CreateAssessmentRequest::class.java),
                            retryCount = cur.getInt(3),
                            createdAtMs = cur.getLong(4),
                        )
                    )
                } catch (_: Exception) {
                }
            }
        }
        return out
    }

    @Synchronized
    fun pendingOutboxCount(): Int {
        helper.readableDatabase.query("SELECT COUNT(*) FROM pending_outbox").use { cur ->
            return if (cur.moveToFirst()) cur.getInt(0) else 0
        }
    }

    @Synchronized
    fun deleteOutboxItem(id: String) {
        helper.writableDatabase.delete("pending_outbox", "id = ?", arrayOf(id))
    }

    @Synchronized
    fun incrementRetry(id: String) {
        helper.writableDatabase.execSQL(
            "UPDATE pending_outbox SET retry_count = retry_count + 1 WHERE id = ?",
            arrayOf(id)
        )
    }

    @Synchronized
    fun putCachedJson(key: String, payloadJson: String) {
        val cv = ContentValues().apply {
            put("k", key)
            put("payload_json", payloadJson)
            put("updated_at_ms", System.currentTimeMillis())
        }
        helper.writableDatabase.insert("cached_kv", SQLiteDatabase.CONFLICT_REPLACE, cv)
    }

    @Synchronized
    fun getCachedJson(key: String): String? {
        helper.readableDatabase.query("SELECT payload_json FROM cached_kv WHERE k = ?", arrayOf(key)).use { cur ->
            if (cur.moveToFirst()) return cur.getString(0)
        }
        return null
    }

    @Synchronized
    fun clearAllClinicalData() {
        val db = helper.writableDatabase
        db.beginTransaction()
        try {
            db.delete("cached_patients", null, null)
            db.delete("cached_series", null, null)
            db.delete("pending_outbox", null, null)
            db.delete("cached_kv", null, null)
            db.setTransactionSuccessful()
        } finally {
            db.endTransaction()
        }
    }

    companion object {
        @Volatile
        private var loaded = false

        private fun ensureSqlCipherLoaded() {
            if (!loaded) {
                synchronized(this) {
                    if (!loaded) {
                        System.loadLibrary("sqlcipher")
                        loaded = true
                    }
                }
            }
        }
    }
}
