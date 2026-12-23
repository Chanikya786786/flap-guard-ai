package com.flapguard.v3

import android.os.Bundle
import androidx.activity.ComponentActivity
import androidx.activity.compose.setContent
import androidx.activity.enableEdgeToEdge
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.Button
import androidx.compose.material3.Card
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Scaffold
import androidx.compose.material3.Switch
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.unit.dp
import com.flapguard.v3.core.MobileConformalDecision
import com.flapguard.v3.core.MobileDischargeDecision
import com.flapguard.v3.core.MobileGateDecision
import com.flapguard.v3.safety.FlapGuardBridge
import com.flapguard.v3.theme.FlapGuardTheme

class MainActivity : ComponentActivity() {
    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        enableEdgeToEdge()
        setContent {
            var oledDark by remember { mutableStateOf(true) }
            FlapGuardTheme(oledDark = oledDark) {
                FlapGuardBedsideScreen(
                    oledDark = oledDark,
                    onToggleTheme = { oledDark = it },
                )
            }
        }
    }
}

@Composable
fun FlapGuardBedsideScreen(
    oledDark: Boolean,
    onToggleTheme: (Boolean) -> Unit,
) {
    var flapTemp by remember { mutableStateOf("34.2") }
    var ctrlTemp by remember { mutableStateOf("36.5") }
    var spo2 by remember { mutableStateOf("78.5") }
    var doppler by remember { mutableStateOf("9.2") }
    var openAlerts by remember { mutableIntStateOf(1) }

    var gateDecision by remember { mutableStateOf<MobileGateDecision?>(null) }
    var conformalDecision by remember { mutableStateOf<MobileConformalDecision?>(null) }
    var dischargeDecision by remember { mutableStateOf<MobileDischargeDecision?>(null) }

    Scaffold(modifier = Modifier.fillMaxSize()) { innerPadding ->
        Column(
            modifier = Modifier
                .fillMaxSize()
                .padding(innerPadding)
                .padding(16.dp)
                .verticalScroll(rememberScrollState()),
            verticalArrangement = Arrangement.spacedBy(12.dp),
        ) {
            Row(
                modifier = Modifier.fillMaxWidth(),
                horizontalArrangement = Arrangement.SpaceBetween,
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Column(modifier = Modifier.weight(1f)) {
                    Text(
                        text = "FlapGuard v3 Bedside",
                        style = MaterialTheme.typography.headlineSmall,
                    )
                    Text(
                        text = "Kani-Verified Rust UniFFI · CameraX RAW DNG · AETHER DSP",
                        style = MaterialTheme.typography.bodySmall,
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                    )
                }
                Row(verticalAlignment = Alignment.CenterVertically) {
                    Text("OLED Dark", modifier = Modifier.padding(end = 8.dp))
                    Switch(checked = oledDark, onCheckedChange = onToggleTheme)
                }
            }

            Card(modifier = Modifier.fillMaxWidth()) {
                Column(
                    modifier = Modifier.padding(16.dp),
                    verticalArrangement = Arrangement.spacedBy(8.dp),
                ) {
                    Text("Physiological Gate & Mondrian Triage", style = MaterialTheme.typography.titleMedium)
                    Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                        OutlinedButton(onClick = {
                            flapTemp = "36.2"; ctrlTemp = "36.6"; spo2 = "95.0"; doppler = "19.5"
                        }) { Text("Normal") }
                        OutlinedButton(onClick = {
                            flapTemp = "34.0"; ctrlTemp = "36.5"; spo2 = "76.0"; doppler = "9.0"
                        }) { Text("Venous") }
                        OutlinedButton(onClick = {
                            flapTemp = "36.0"; ctrlTemp = "36.5"; spo2 = "9.0"; doppler = "18.0"
                        }) { Text("Detached") }
                    }

                    OutlinedTextField(
                        value = flapTemp,
                        onValueChange = { flapTemp = it },
                        label = { Text("Flap Temp (°C)") },
                        modifier = Modifier.fillMaxWidth(),
                    )
                    OutlinedTextField(
                        value = ctrlTemp,
                        onValueChange = { ctrlTemp = it },
                        label = { Text("Control Temp (°C)") },
                        modifier = Modifier.fillMaxWidth(),
                    )
                    OutlinedTextField(
                        value = spo2,
                        onValueChange = { spo2 = it },
                        label = { Text("Tissue SpO2 (%)") },
                        modifier = Modifier.fillMaxWidth(),
                    )
                    OutlinedTextField(
                        value = doppler,
                        onValueChange = { doppler = it },
                        label = { Text("Doppler Flow (cm/s)") },
                        modifier = Modifier.fillMaxWidth(),
                    )

                    Button(
                        onClick = {
                            val gate = FlapGuardBridge.evaluateVitals(
                                flapTempC = flapTemp.toDoubleOrNull(),
                                controlTempC = ctrlTemp.toDoubleOrNull(),
                                tissueSpo2Pct = spo2.toDoubleOrNull(),
                                dopplerFlowCms = doppler.toDoubleOrNull(),
                            )
                            gateDecision = gate
                            if (gate.status == "valid") {
                                val probs = FlapGuardBridge.computeDemoProbabilities(
                                    tempDeltaC = gate.tempDeltaC ?: 0.5,
                                    spo2Pct = gate.tissueSpo2Pct ?: 94.0,
                                    dopplerCms = gate.dopplerFlowCms ?: 18.0,
                                )
                                val bits =
                                    (if (gate.tempDeltaC != null) 1 else 0) or
                                        (if (gate.tissueSpo2Pct != null) 2 else 0) or
                                        (if (gate.dopplerFlowCms != null) 4 else 0)
                                val conf = FlapGuardBridge.evaluateMondrian(probs = probs, availableModalityBits = bits)
                                conformalDecision = conf
                                if (conf.abstainedOod || conf.conformalSet.any { it != "Normal" }) {
                                    openAlerts += 1
                                }
                            } else {
                                conformalDecision = null
                            }
                        },
                        modifier = Modifier.fillMaxWidth(),
                    ) {
                        Text("Run Rust UniFFI Safety Check")
                    }

                    gateDecision?.let { gate ->
                        Text(
                            text = if (gate.status == "artifact") {
                                "ALARM SUPPRESSED · Artifact: ${gate.artifactCode}"
                            } else {
                                "Gate: ${gate.status} (${gate.modalityCount} modalities, ΔT=${gate.tempDeltaC ?: "N/A"}°C)"
                            },
                            style = MaterialTheme.typography.bodyMedium,
                        )
                    }
                    conformalDecision?.let { conf ->
                        Text(
                            text = "Mondrian 90% Set: ${conf.conformalSet.joinToString()} | Next Check: ${conf.nextBestCheck ?: "None"}",
                            style = MaterialTheme.typography.bodyMedium,
                        )
                    }
                }
            }

            Card(modifier = Modifier.fillMaxWidth()) {
                Column(
                    modifier = Modifier.padding(16.dp),
                    verticalArrangement = Arrangement.spacedBy(8.dp),
                ) {
                    Text("Formally Verified Discharge Guard", style = MaterialTheme.typography.titleMedium)
                    Text("Open Alerts: $openAlerts")
                    Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                        Button(onClick = { dischargeDecision = FlapGuardBridge.checkDischarge(openAlerts) }) {
                            Text("Check Discharge")
                        }
                        OutlinedButton(onClick = { openAlerts = 0 }) {
                            Text("Resolve Alerts (0)")
                        }
                    }
                    dischargeDecision?.let { d ->
                        Text(
                            text = if (d.allowed) {
                                "DISCHARGE ALLOWED (0 open alerts)"
                            } else {
                                "DISCHARGE BLOCKED (HTTP 409 · ${d.openAlerts} open alerts)"
                            },
                        )
                    }
                }
            }
        }
    }
}
