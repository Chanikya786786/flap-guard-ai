package com.flapguard.ai

import android.content.res.ColorStateList
import android.view.LayoutInflater
import android.view.View
import android.view.ViewGroup
import android.widget.LinearLayout
import android.widget.TextView
import androidx.core.content.ContextCompat
import androidx.recyclerview.widget.DiffUtil
import androidx.recyclerview.widget.ListAdapter
import androidx.recyclerview.widget.RecyclerView
import com.google.android.material.button.MaterialButton
import com.google.android.material.card.MaterialCardView
import java.util.Locale

class PatientAdapter(
    private val onCardClick: (PatientItem) -> Unit,
    private val onAssessClick: (PatientItem) -> Unit = {}
) : ListAdapter<PatientItem, PatientAdapter.PatientViewHolder>(DIFF) {

    override fun submitList(list: List<PatientItem>?) {
        super.submitList(list?.toList())
    }

    override fun onCreateViewHolder(parent: ViewGroup, viewType: Int): PatientViewHolder {
        val view = LayoutInflater.from(parent.context)
            .inflate(R.layout.item_patient_card, parent, false)
        return PatientViewHolder(view)
    }

    override fun onBindViewHolder(holder: PatientViewHolder, position: Int) {
        val item = getItem(position)
        val ctx = holder.itemView.context

        holder.tvName.text = item.fullName
        holder.tvMrn.text = String.format(Locale.US, "%s · %dy · %.1fh post-op", item.mrn, item.age, item.hoursPostOp)
        holder.tvFlap.text = "${item.flapType} — ${item.surgerySite}"

        // Subtle clinical wash ONLY on Critical rows for immediate triage separation
        holder.card.setCardBackgroundColor(
            ContextCompat.getColor(
                ctx,
                if (item.riskTier == "Critical") R.color.fg_danger_row else R.color.fg_surface
            )
        )

        val (badgeLabel, badgeBgRes, badgeFgRes) = when (item.riskTier) {
            "Critical" -> Triple("Critical", R.color.fg_danger, R.color.white)
            "High" -> Triple("High Risk", R.color.fg_warning, R.color.white)
            "Moderate" -> Triple("Watch", R.color.fg_info_bg, R.color.fg_info)
            "Low" -> Triple("Healthy", R.color.fg_success_bg, R.color.fg_success)
            else -> Triple("New", R.color.fg_surface_soft, R.color.fg_text_muted)
        }

        holder.tvBadge.text = badgeLabel
        holder.tvBadge.backgroundTintList = ColorStateList.valueOf(ContextCompat.getColor(ctx, badgeBgRes))
        holder.tvBadge.setTextColor(ContextCompat.getColor(ctx, badgeFgRes))

        val isUrgent = item.riskTier == "Critical" || item.riskTier == "High"
        holder.btnCardAssess.backgroundTintList = ColorStateList.valueOf(
            ContextCompat.getColor(ctx, if (isUrgent) R.color.fg_cta_bg else R.color.fg_primary_soft)
        )
        holder.btnCardAssess.setTextColor(
            ContextCompat.getColor(ctx, if (isUrgent) R.color.fg_cta_text else R.color.fg_primary_text)
        )

        if (item.checkScheduleLabel.isNotBlank()) {
            holder.tvCheckSchedule.visibility = View.VISIBLE
            holder.tvCheckSchedule.text = formatScheduleLabel(item.checkScheduleLabel)
            holder.tvCheckSchedule.setTextColor(
                ContextCompat.getColor(ctx, if (item.checkOverdue) R.color.fg_danger else R.color.fg_success)
            )
        } else {
            holder.tvCheckSchedule.visibility = View.GONE
        }

        holder.tvOodBadge.visibility = if (item.oodFlag) View.VISIBLE else View.GONE

        val colNormal = ContextCompat.getColor(ctx, R.color.fg_text_primary)
        val colDanger = ContextCompat.getColor(ctx, R.color.fg_danger)

        if (item.tempDeltaC != null && item.spo2Pct != null && item.dopplerCmS != null) {
            holder.layoutVitalsStrip.visibility = View.VISIBLE
            holder.tvVitals.visibility = View.GONE
            holder.tvMetricDelta.text = String.format(Locale.US, "%.1f°C", item.tempDeltaC)
            holder.tvMetricSpo2.text = String.format(Locale.US, "%.1f%%", item.spo2Pct)
            holder.tvMetricDoppler.text = String.format(Locale.US, "%.1f", item.dopplerCmS)

            holder.tvMetricDelta.setTextColor(if (item.tempDeltaC >= 1.8) colDanger else colNormal)
            holder.tvMetricSpo2.setTextColor(if (item.spo2Pct < 90.0) colDanger else colNormal)
            holder.tvMetricDoppler.setTextColor(if (item.dopplerCmS < 12.0) colDanger else colNormal)
        } else {
            holder.layoutVitalsStrip.visibility = View.GONE
            holder.tvVitals.visibility = View.VISIBLE
            holder.tvVitals.text = "Awaiting initial flap assessment — tap to open chart"
        }

        holder.btnCardAssess.setOnClickListener { onAssessClick(item) }
        holder.card.setOnClickListener { onCardClick(item) }
    }

    companion object {
        private val DIFF = object : DiffUtil.ItemCallback<PatientItem>() {
            override fun areItemsTheSame(oldItem: PatientItem, newItem: PatientItem): Boolean =
                oldItem.id == newItem.id

            override fun areContentsTheSame(oldItem: PatientItem, newItem: PatientItem): Boolean =
                oldItem == newItem
        }
    }

    class PatientViewHolder(view: View) : RecyclerView.ViewHolder(view) {
        val card: MaterialCardView = view.findViewById(R.id.card_patient)
        val tvName: TextView = view.findViewById(R.id.tv_patient_name)
        val tvMrn: TextView = view.findViewById(R.id.tv_patient_mrn)
        val tvBadge: TextView = view.findViewById(R.id.tv_risk_badge)
        val tvFlap: TextView = view.findViewById(R.id.tv_patient_flap)
        val tvCheckSchedule: TextView = view.findViewById(R.id.tv_check_schedule)
        val tvOodBadge: TextView = view.findViewById(R.id.tv_card_ood_badge)
        val layoutVitalsStrip: LinearLayout = view.findViewById(R.id.layout_vitals_strip)
        val tvMetricDelta: TextView = view.findViewById(R.id.tv_metric_delta)
        val tvMetricSpo2: TextView = view.findViewById(R.id.tv_metric_spo2)
        val tvMetricDoppler: TextView = view.findViewById(R.id.tv_metric_doppler)
        val btnCardAssess: MaterialButton = view.findViewById(R.id.btn_card_assess)
        val tvVitals: TextView = view.findViewById(R.id.tv_patient_vitals)
    }
}
