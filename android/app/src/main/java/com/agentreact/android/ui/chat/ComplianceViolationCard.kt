package com.agentreact.android.ui.chat

import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.background
import androidx.compose.foundation.isSystemInDarkTheme
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.rounded.GppMaybe
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.luminance
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import com.agentreact.android.core.network.ComplianceViolationItem

/**
 * 1:1 复刻网页原版（ConversationTurnItem.tsx）合规告警卡片：
 * - 暖琥珀色底 + 细琥珀边框（深色/AMOLED 主题自动切换柔和暗琥珀，拒绝刺眼大红）；
 * - 左侧圆角底托盾牌图标 + 醒目标题「内容违反世界和平」；
 * - 命中规则以独立圆角标签（FlowRow）展示，无规则时回退展示 notice 文本。
 */
@OptIn(ExperimentalLayoutApi::class)
@Composable
fun ComplianceViolationCard(
    violation: ComplianceViolationItem,
    modifier: Modifier = Modifier,
) {
    val isDark = MaterialTheme.colorScheme.surface.luminance() < 0.5f || isSystemInDarkTheme()

    val cardBg = if (isDark) Color(0xFF2B2112) else Color(0xFFFFFBEB)
    val cardBorder = if (isDark) Color(0xFF6B4E1B) else Color(0xFFFDE68A)
    val iconBadgeBg = if (isDark) Color(0xFF453112) else Color(0xFFFEF3C7)
    val iconTint = if (isDark) Color(0xFFFBBF24) else Color(0xFFB45309)
    val titleColor = if (isDark) Color(0xFFFEF3C7) else Color(0xFF451A03)
    val bodyColor = if (isDark) Color(0xFFFDE68A) else Color(0xFF78350F)
    val chipBg = if (isDark) Color(0xFF3A2A14) else Color(0xCCFFFFFF)
    val chipBorder = if (isDark) Color(0xFF855F20) else Color(0xCCFCD34D)

    Surface(
        shape = RoundedCornerShape(16.dp),
        color = cardBg,
        border = BorderStroke(1.dp, cardBorder),
        shadowElevation = if (isDark) 0.dp else 1.dp,
        modifier = modifier.fillMaxWidth(),
    ) {
        Row(
            modifier = Modifier.padding(horizontal = 14.dp, vertical = 13.dp),
            horizontalArrangement = Arrangement.spacedBy(10.dp),
            verticalAlignment = Alignment.Top,
        ) {
            Box(
                modifier = Modifier
                    .padding(top = 1.dp)
                    .size(28.dp)
                    .clip(RoundedCornerShape(8.dp))
                    .background(iconBadgeBg),
                contentAlignment = Alignment.Center,
            ) {
                Icon(
                    imageVector = Icons.Rounded.GppMaybe,
                    contentDescription = null,
                    tint = iconTint,
                    modifier = Modifier.size(16.dp),
                )
            }

            Column(modifier = Modifier.weight(1f)) {
                Text(
                    text = "内容违反世界和平",
                    style = MaterialTheme.typography.titleSmall.copy(
                        fontSize = 14.sp,
                        fontWeight = FontWeight.SemiBold,
                    ),
                    color = titleColor,
                )

                if (violation.violatedRules.isNotEmpty()) {
                    Spacer(modifier = Modifier.height(7.dp))
                    FlowRow(
                        horizontalArrangement = Arrangement.spacedBy(6.dp),
                        verticalArrangement = Arrangement.spacedBy(6.dp),
                    ) {
                        violation.violatedRules.forEach { rule ->
                            Surface(
                                shape = RoundedCornerShape(7.dp),
                                color = chipBg,
                                border = BorderStroke(1.dp, chipBorder),
                            ) {
                                Text(
                                    text = rule,
                                    style = MaterialTheme.typography.bodySmall.copy(
                                        fontSize = 12.5.sp,
                                        fontWeight = FontWeight.Medium,
                                        lineHeight = 18.sp,
                                    ),
                                    color = bodyColor,
                                    modifier = Modifier.padding(horizontal = 9.dp, vertical = 4.dp),
                                )
                            }
                        }
                    }
                } else if (violation.notice.isNotBlank()) {
                    Spacer(modifier = Modifier.height(5.dp))
                    Text(
                        text = violation.notice,
                        style = MaterialTheme.typography.bodySmall.copy(
                            fontSize = 13.sp,
                            lineHeight = 19.sp,
                        ),
                        color = bodyColor,
                    )
                }
            }
        }
    }
}
