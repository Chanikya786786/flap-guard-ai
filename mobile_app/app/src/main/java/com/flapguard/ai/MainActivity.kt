package com.flapguard.ai

import android.content.Context
import android.content.Intent
import android.content.res.ColorStateList
import android.graphics.Color
import android.os.Bundle
import android.os.Handler
import android.os.Looper
import android.view.View
import android.widget.LinearLayout
import android.widget.ProgressBar
import android.widget.TextView
import android.text.InputFilter
import android.text.InputType
import androidx.appcompat.app.AppCompatActivity
import androidx.core.content.ContextCompat
import com.google.android.material.bottomsheet.BottomSheetBehavior
import com.google.android.material.bottomsheet.BottomSheetDialog
import com.google.android.material.button.MaterialButton
import com.google.android.material.card.MaterialCardView
import com.google.android.material.chip.Chip
import com.google.android.material.chip.ChipGroup
import com.google.android.material.dialog.MaterialAlertDialogBuilder
import com.google.android.material.textfield.TextInputEditText
import com.google.android.material.textfield.TextInputLayout
import org.json.JSONObject
import java.time.Instant
import java.time.ZoneId
import java.time.format.DateTimeFormatter
import java.util.Locale
import java.util.concurrent.Executors

class MainActivity : AppCompatActivity() {

    private val executor = Executors.newFixedThreadPool(2)
    private val mainHandler = Handler(Looper.getMainLooper())
    private var isRegisterMode = false

    override fun onCreate(savedInstanceState: Bundle?) {
        SecurePrefs.applySavedTheme(this)
        super.onCreate(savedInstanceState)

        val prefs = getSharedPreferences(ApiClient.PREFS_NAME, Context.MODE_PRIVATE)
        if (SecurePrefs.getAuthToken(this).isNotBlank()) {
            startActivity(Intent(this, DashboardActivity::class.java))
            finish()
            return
        }

        setContentView(R.layout.activity_main)

        val tvConnectionPill = findViewById<TextView>(R.id.tv_connection_pill)
        val btnConnectionSettings = findViewById<LinearLayout>(R.id.btn_connection_settings)
        val btnModeLogin = findViewById<MaterialButton>(R.id.btn_mode_login)
        val btnModeRegister = findViewById<MaterialButton>(R.id.btn_mode_register)
        val tilFullName = findViewById<TextInputLayout>(R.id.til_full_name)
        val etFullName = findViewById<TextInputEditText>(R.id.et_full_name)
        val layoutRole = findViewById<LinearLayout>(R.id.layout_role_container)
        val chipGroupRole = findViewById<ChipGroup>(R.id.chip_group_role)
        val tilEmail = findViewById<TextInputLayout>(R.id.til_email)
        val etEmail = findViewById<TextInputEditText>(R.id.et_email)
        val tilPassword = findViewById<TextInputLayout>(R.id.til_password)
        val etPassword = findViewById<TextInputEditText>(R.id.et_password)
        val btnSubmit = findViewById<MaterialButton>(R.id.btn_auth_submit)
        val btnEmailOtp = findViewById<MaterialButton>(R.id.btn_email_otp)
        val progressAuth = findViewById<ProgressBar>(R.id.progress_auth)
        val tvStatus = findViewById<TextView>(R.id.tv_auth_status)

        fun refreshConnectionBadge() {
            val usb = ApiClient.isLocalUsbMode(this)
            tvConnectionPill.text = if (usb) {
                "Local USB Mode  •  Switch"
            } else {
                "Live Cloud  •  Switch"
            }
        }
        refreshConnectionBadge()

        btnConnectionSettings.setOnClickListener {
            showConnectionSheet {
                refreshConnectionBadge()
                tvStatus.text = ""
            }
        }

        fun updateMode(register: Boolean) {
            isRegisterMode = register
            tilFullName.visibility = if (register) View.VISIBLE else View.GONE
            layoutRole.visibility = if (register) View.VISIBLE else View.GONE
            btnEmailOtp.visibility = if (register) View.GONE else View.VISIBLE
            btnSubmit.text = if (register) "Create Clinician Account" else "Sign In"

            val activeBg = ColorStateList.valueOf(ContextCompat.getColor(this, R.color.fg_primary))
            val idleBg = ColorStateList.valueOf(Color.TRANSPARENT)
            val idleText = ContextCompat.getColor(this, R.color.fg_text_secondary)
            btnModeLogin.backgroundTintList = if (!register) activeBg else idleBg
            btnModeLogin.setTextColor(if (!register) Color.WHITE else idleText)
            btnModeRegister.backgroundTintList = if (register) activeBg else idleBg
            btnModeRegister.setTextColor(if (register) Color.WHITE else idleText)

            tilFullName.error = null
            tilEmail.error = null
            tilPassword.error = null
            tvStatus.text = ""
        }

        btnModeLogin.setOnClickListener { updateMode(false) }
        btnModeRegister.setOnClickListener { updateMode(true) }
        btnEmailOtp.setOnClickListener {
            showEmailOtpSheet(etEmail.text?.toString()?.trim().orEmpty(), prefs)
        }

        btnSubmit.setOnClickListener {
            tilFullName.error = null
            tilEmail.error = null
            tilPassword.error = null

            val serverUrl = ApiClient.getServerUrl(this)
            val email = etEmail.text?.toString()?.trim().orEmpty()
            val password = etPassword.text?.toString().orEmpty()
            val fullName = etFullName.text?.toString()?.trim().orEmpty()
            val checkedRoleId = chipGroupRole.checkedChipId
            val role = findViewById<Chip>(checkedRoleId)?.text?.toString() ?: "Surgeon"

            if (isRegisterMode && fullName.length < 2) {
                tilFullName.error = "Enter your full name"
                return@setOnClickListener
            }
            if (email.isBlank() || !email.contains("@")) {
                tilEmail.error = "Enter a valid hospital email"
                return@setOnClickListener
            }
            if (password.length < 8) {
                tilPassword.error = "Password must be 8+ characters"
                tvStatus.setTextColor(ContextCompat.getColor(this, R.color.fg_danger))
                tvStatus.text = "Enter a valid email and password (8+ characters)."
                return@setOnClickListener
            }

            btnSubmit.isEnabled = false
            progressAuth.visibility = View.VISIBLE
            tvStatus.setTextColor(ContextCompat.getColor(this, R.color.fg_primary))
            tvStatus.text = if (ApiClient.isLocalUsbMode(this)) {
                "Connecting to local USB server..."
            } else {
                "Signing in to FlapGuard Cloud..."
            }

            executor.execute {
                val payload = JSONObject().apply {
                    put("email", email)
                    put("password", password)
                    if (isRegisterMode) {
                        put("full_name", fullName)
                        put("role", role)
                    }
                }
                val endpoint = if (isRegisterMode) "/mobile/register" else "/mobile/login"
                val result = ApiClient.request(serverUrl, endpoint, "POST", payload)

                mainHandler.post {
                    btnSubmit.isEnabled = true
                    progressAuth.visibility = View.GONE
                    if (result.ok) {
                        val token = result.json.optString("token")
                        val userObj = result.json.optJSONObject("user")
                        val photo = userObj?.optString("profile_photo", "").orEmpty()
                        SecurePrefs.saveAuthToken(this, token)
                        prefs.edit()
                            .putString("user_name", userObj?.optString("full_name") ?: email)
                            .putString("user_role", userObj?.optString("role") ?: "Surgeon")
                            .putString("user_email", userObj?.optString("email") ?: email)
                            .putString("user_photo", if (photo == "null") "" else photo)
                            .apply()

                        startActivity(Intent(this, DashboardActivity::class.java))
                        finish()
                    } else if (!isRegisterMode && result.json.optString("code") == "ACCOUNT_DELETION_PENDING") {
                        val deadlineIso = result.json.optString("scheduled_deletion_at", "")
                        val daysRem = result.json.optInt("days_remaining", 30)
                        val hrsRem = result.json.optInt("hours_remaining", 0)
                        val formattedDeadline = try {
                            val inst = Instant.parse(deadlineIso).atZone(ZoneId.systemDefault())
                            DateTimeFormatter.ofPattern("dd MMM yyyy, HH:mm", Locale.US).format(inst)
                        } catch (_: Exception) {
                            deadlineIso
                        }
                        tvStatus.setTextColor(ContextCompat.getColor(this, R.color.fg_warning))
                        tvStatus.text = "Deletion scheduled ($daysRem d $hrsRem h left)."
                        MaterialAlertDialogBuilder(this)
                            .setTitle("Restore Your Account?")
                            .setMessage(
                                "This account is scheduled for permanent deletion on $formattedDeadline " +
                                "($daysRem days, $hrsRem hours remaining).\n\nCancel deletion and sign back in?"
                            )
                            .setPositiveButton("Restore Account") { _, _ ->
                                btnSubmit.isEnabled = false
                                progressAuth.visibility = View.VISIBLE
                                executor.execute {
                                    val restoreBody = JSONObject()
                                        .put("email", email)
                                        .put("password", password)
                                        .put("restore", true)
                                    val rRes = ApiClient.request(serverUrl, "/mobile/login", "POST", restoreBody)
                                    mainHandler.post {
                                        btnSubmit.isEnabled = true
                                        progressAuth.visibility = View.GONE
                                        if (rRes.ok) {
                                            val tok = rRes.json.optString("token")
                                            val uObj = rRes.json.optJSONObject("user")
                                            val ph = uObj?.optString("profile_photo", "").orEmpty()
                                            SecurePrefs.saveAuthToken(this, tok)
                                            prefs.edit()
                                                .putString("user_name", uObj?.optString("full_name") ?: email)
                                                .putString("user_role", uObj?.optString("role") ?: "Surgeon")
                                                .putString("user_email", uObj?.optString("email") ?: email)
                                                .putString("user_photo", if (ph == "null") "" else ph)
                                                .apply()
                                            startActivity(Intent(this, DashboardActivity::class.java))
                                            finish()
                                        } else {
                                            tvStatus.setTextColor(ContextCompat.getColor(this, R.color.fg_danger))
                                            tvStatus.text = rRes.errorMessage
                                        }
                                    }
                                }
                            }
                            .setNegativeButton("Keep Scheduled", null)
                            .show()
                    } else {
                        tvStatus.setTextColor(ContextCompat.getColor(this, R.color.fg_danger))
                        tvStatus.text = result.errorMessage
                    }
                }
            }
        }
    }

    private fun showEmailOtpSheet(prefillEmail: String, prefs: android.content.SharedPreferences) {
        val sheet = BottomSheetDialog(this)
        val dp = { v: Int -> (v * resources.displayMetrics.density).toInt() }
        val root = LinearLayout(this).apply {
            orientation = LinearLayout.VERTICAL
            setPadding(dp(20), dp(18), dp(20), dp(24))
            setBackgroundColor(ContextCompat.getColor(this@MainActivity, R.color.fg_surface))
        }
        val title = TextView(this).apply {
            text = "Email Code Sign-In & Recovery"
            textSize = 18f
            setTypeface(typeface, android.graphics.Typeface.BOLD)
            setTextColor(ContextCompat.getColor(this@MainActivity, R.color.fg_text_primary))
        }
        val sub = TextView(this).apply {
            text = "Works over hospital Wi-Fi with zero SMS delay. Choose one-time sign-in or password reset."
            textSize = 12.5f
            setTextColor(ContextCompat.getColor(this@MainActivity, R.color.fg_text_muted))
            setPadding(0, dp(4), 0, dp(12))
        }

        var purpose = "login"
        val modeRow = LinearLayout(this).apply {
            orientation = LinearLayout.HORIZONTAL
            setPadding(0, 0, 0, dp(12))
        }
        val btnOtpLoginMode = MaterialButton(this).apply {
            text = "Code Sign-In"
            isAllCaps = false
            layoutParams = LinearLayout.LayoutParams(0, dp(40), 1f).apply { marginEnd = dp(8) }
            cornerRadius = dp(10)
        }
        val btnOtpResetMode = MaterialButton(this).apply {
            text = "Reset Password"
            isAllCaps = false
            layoutParams = LinearLayout.LayoutParams(0, dp(40), 1f)
            cornerRadius = dp(10)
        }
        modeRow.addView(btnOtpLoginMode)
        modeRow.addView(btnOtpResetMode)

        val etOtpEmail = android.widget.EditText(this).apply {
            hint = "Hospital Email"
            inputType = InputType.TYPE_TEXT_VARIATION_EMAIL_ADDRESS
            setText(prefillEmail)
            setTextColor(ContextCompat.getColor(this@MainActivity, R.color.fg_text_primary))
            setHintTextColor(ContextCompat.getColor(this@MainActivity, R.color.fg_text_muted))
            setPadding(dp(12), dp(10), dp(12), dp(10))
            setBackgroundResource(R.drawable.bg_numeric_well)
        }
        val btnSendOtp = MaterialButton(this).apply {
            text = "Send 6-Digit Code"
            isAllCaps = false
            layoutParams = LinearLayout.LayoutParams(LinearLayout.LayoutParams.MATCH_PARENT, dp(44)).apply {
                topMargin = dp(10)
            }
            cornerRadius = dp(12)
            backgroundTintList = ColorStateList.valueOf(ContextCompat.getColor(this@MainActivity, R.color.fg_primary_soft))
            setTextColor(ContextCompat.getColor(this@MainActivity, R.color.fg_primary_text))
            elevation = 0f
        }
        val etOtpCode = android.widget.EditText(this).apply {
            hint = "6-Digit Code (000000)"
            inputType = InputType.TYPE_CLASS_NUMBER
            filters = arrayOf(InputFilter.LengthFilter(6))
            setTextColor(ContextCompat.getColor(this@MainActivity, R.color.fg_text_primary))
            setHintTextColor(ContextCompat.getColor(this@MainActivity, R.color.fg_text_muted))
            setPadding(dp(12), dp(10), dp(12), dp(10))
            setBackgroundResource(R.drawable.bg_numeric_well)
            layoutParams = LinearLayout.LayoutParams(LinearLayout.LayoutParams.MATCH_PARENT, LinearLayout.LayoutParams.WRAP_CONTENT).apply {
                topMargin = dp(10)
            }
        }
        val etNewPw = android.widget.EditText(this).apply {
            hint = "New Password (8+ characters)"
            inputType = InputType.TYPE_CLASS_TEXT or InputType.TYPE_TEXT_VARIATION_PASSWORD
            setTextColor(ContextCompat.getColor(this@MainActivity, R.color.fg_text_primary))
            setHintTextColor(ContextCompat.getColor(this@MainActivity, R.color.fg_text_muted))
            setPadding(dp(12), dp(10), dp(12), dp(10))
            setBackgroundResource(R.drawable.bg_numeric_well)
            visibility = View.GONE
            layoutParams = LinearLayout.LayoutParams(LinearLayout.LayoutParams.MATCH_PARENT, LinearLayout.LayoutParams.WRAP_CONTENT).apply {
                topMargin = dp(10)
            }
        }
        val btnVerifyOtp = MaterialButton(this).apply {
            text = "Verify & Sign In"
            isAllCaps = false
            layoutParams = LinearLayout.LayoutParams(LinearLayout.LayoutParams.MATCH_PARENT, dp(48)).apply {
                topMargin = dp(14)
            }
            cornerRadius = dp(12)
            backgroundTintList = ColorStateList.valueOf(ContextCompat.getColor(this@MainActivity, R.color.fg_primary))
            setTextColor(Color.WHITE)
            elevation = 0f
        }
        val tvOtpStatus = TextView(this).apply {
            text = ""
            textSize = 12.5f
            setPadding(0, dp(10), 0, 0)
            setTextColor(ContextCompat.getColor(this@MainActivity, R.color.fg_text_secondary))
        }

        fun syncOtpMode(newPurpose: String) {
            purpose = newPurpose
            val isReset = purpose == "reset"
            etNewPw.visibility = if (isReset) View.VISIBLE else View.GONE
            btnVerifyOtp.text = if (isReset) "Verify Code & Reset Password" else "Verify & Sign In"
            val actBg = ColorStateList.valueOf(ContextCompat.getColor(this@MainActivity, R.color.fg_primary))
            val idlBg = ColorStateList.valueOf(ContextCompat.getColor(this@MainActivity, R.color.fg_surface_soft))
            val idlFg = ContextCompat.getColor(this@MainActivity, R.color.fg_text_secondary)
            btnOtpLoginMode.backgroundTintList = if (!isReset) actBg else idlBg
            btnOtpLoginMode.setTextColor(if (!isReset) Color.WHITE else idlFg)
            btnOtpResetMode.backgroundTintList = if (isReset) actBg else idlBg
            btnOtpResetMode.setTextColor(if (isReset) Color.WHITE else idlFg)
        }
        syncOtpMode("login")
        btnOtpLoginMode.setOnClickListener { syncOtpMode("login") }
        btnOtpResetMode.setOnClickListener { syncOtpMode("reset") }

        btnSendOtp.setOnClickListener {
            val em = etOtpEmail.text?.toString()?.trim().orEmpty()
            if (em.isBlank() || !em.contains("@")) {
                tvOtpStatus.setTextColor(ContextCompat.getColor(this@MainActivity, R.color.fg_danger))
                tvOtpStatus.text = "Enter a valid hospital email address."
                return@setOnClickListener
            }
            btnSendOtp.isEnabled = false
            tvOtpStatus.setTextColor(ContextCompat.getColor(this@MainActivity, R.color.fg_primary_text))
            tvOtpStatus.text = "Requesting 6-digit verification code..."
            val serverUrl = ApiClient.getServerUrl(this@MainActivity)
            executor.execute {
                val res = ApiClient.request(
                    serverUrl,
                    "/mobile/auth/otp/request",
                    "POST",
                    JSONObject().put("email", em).put("purpose", purpose)
                )
                mainHandler.post {
                    btnSendOtp.isEnabled = true
                    tvOtpStatus.setTextColor(
                        ContextCompat.getColor(this@MainActivity, if (res.ok) R.color.fg_success else R.color.fg_warning)
                    )
                    tvOtpStatus.text = res.json.optString("message", res.errorMessage)
                }
            }
        }

        btnVerifyOtp.setOnClickListener {
            val em = etOtpEmail.text?.toString()?.trim().orEmpty()
            val code = etOtpCode.text?.toString()?.trim().orEmpty()
            val newPw = etNewPw.text?.toString().orEmpty()
            if (code.length != 6) {
                tvOtpStatus.setTextColor(ContextCompat.getColor(this@MainActivity, R.color.fg_danger))
                tvOtpStatus.text = "Enter the 6-digit numeric code."
                return@setOnClickListener
            }
            if (purpose == "reset" && newPw.length < 8) {
                tvOtpStatus.setTextColor(ContextCompat.getColor(this@MainActivity, R.color.fg_danger))
                tvOtpStatus.text = "New password must be at least 8 characters."
                return@setOnClickListener
            }
            btnVerifyOtp.isEnabled = false
            val serverUrl = ApiClient.getServerUrl(this@MainActivity)
            executor.execute {
                val body = JSONObject()
                    .put("email", em)
                    .put("code", code)
                    .put("purpose", purpose)
                if (purpose == "reset") body.put("new_password", newPw)
                val res = ApiClient.request(serverUrl, "/mobile/auth/otp/verify", "POST", body)
                mainHandler.post {
                    btnVerifyOtp.isEnabled = true
                    if (res.ok && purpose == "login") {
                        val tok = res.json.optString("token")
                        val uObj = res.json.optJSONObject("user")
                        val ph = uObj?.optString("profile_photo", "").orEmpty()
                        SecurePrefs.saveAuthToken(this@MainActivity, tok)
                        prefs.edit()
                            .putString("user_name", uObj?.optString("full_name") ?: em)
                            .putString("user_role", uObj?.optString("role") ?: "Surgeon")
                            .putString("user_email", uObj?.optString("email") ?: em)
                            .putString("user_photo", if (ph == "null") "" else ph)
                            .apply()
                        sheet.dismiss()
                        startActivity(Intent(this@MainActivity, DashboardActivity::class.java))
                        finish()
                    } else if (res.ok) {
                        tvOtpStatus.setTextColor(ContextCompat.getColor(this@MainActivity, R.color.fg_success))
                        tvOtpStatus.text = res.json.optString("message", "Password updated. Sign in now.")
                    } else {
                        tvOtpStatus.setTextColor(ContextCompat.getColor(this@MainActivity, R.color.fg_danger))
                        tvOtpStatus.text = res.errorMessage
                    }
                }
            }
        }

        root.addView(title)
        root.addView(sub)
        root.addView(modeRow)
        root.addView(etOtpEmail)
        root.addView(btnSendOtp)
        root.addView(etOtpCode)
        root.addView(etNewPw)
        root.addView(btnVerifyOtp)
        root.addView(tvOtpStatus)
        sheet.setContentView(root)
        sheet.behavior.state = BottomSheetBehavior.STATE_EXPANDED
        sheet.show()
    }

    private fun showConnectionSheet(onChanged: () -> Unit) {
        val sheet = BottomSheetDialog(this)
        val view = layoutInflater.inflate(R.layout.sheet_connection_mode, null)
        sheet.setContentView(view)
        sheet.behavior.state = BottomSheetBehavior.STATE_EXPANDED
        sheet.behavior.skipCollapsed = true

        val cloudCard = view.findViewById<MaterialCardView>(R.id.option_live_cloud)
        val usbCard = view.findViewById<MaterialCardView>(R.id.option_local_usb)

        val usb = ApiClient.isLocalUsbMode(this)
        val activeColor = ContextCompat.getColor(this, R.color.fg_primary)
        val idleColor = ContextCompat.getColor(this, R.color.fg_divider)
        cloudCard.strokeColor = if (!usb) activeColor else idleColor
        usbCard.strokeColor = if (usb) activeColor else idleColor

        cloudCard.setOnClickListener {
            ApiClient.setLocalUsbMode(this, false)
            onChanged()
            sheet.dismiss()
        }
        usbCard.setOnClickListener {
            ApiClient.setLocalUsbMode(this, true)
            onChanged()
            sheet.dismiss()
        }
        sheet.show()
    }

    override fun onDestroy() {
        super.onDestroy()
        executor.shutdownNow()
    }
}
