package com.agentreact.android.core.audio

import android.app.ForegroundServiceStartNotAllowedException
import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.app.Service
import android.content.Context
import android.content.Intent
import android.content.pm.ServiceInfo
import android.os.Build
import android.os.IBinder
import android.util.Log
import androidx.core.app.NotificationCompat
import com.agentreact.android.MainActivity
import com.agentreact.android.voice.CallForegroundGuard

/**
 * Android 前台保活服务适配器（实现 [CallForegroundGuard]）。
 */
class AndroidCallForegroundGuard(private val context: Context) : CallForegroundGuard {
    override fun start() {
        runCatching { VoiceCallForegroundService.start(context) }
    }

    override fun stop() {
        runCatching { VoiceCallForegroundService.stop(context) }
    }
}

/**
 * 语音通话前台服务：保障锁屏或切换应用后麦克风采集与音频播报不被 Android 系统挂起。
 */
class VoiceCallForegroundService : Service() {

    companion object {
        private const val TAG = "VoiceCallFgs"
        private const val CHANNEL_ID = "agent_voice_call"
        private const val NOTIFICATION_ID = 4101

        fun start(context: Context) {
            val intent = Intent(context, VoiceCallForegroundService::class.java)
            context.startForegroundService(intent)
        }

        fun stop(context: Context) {
            context.stopService(Intent(context, VoiceCallForegroundService::class.java))
        }
    }

    override fun onStartCommand(intent: Intent?, flags: Int, startId: Int): Int {
        ensureChannel()
        val notification = buildNotification()
        try {
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q) {
                startForeground(
                    NOTIFICATION_ID,
                    notification,
                    ServiceInfo.FOREGROUND_SERVICE_TYPE_MICROPHONE or ServiceInfo.FOREGROUND_SERVICE_TYPE_MEDIA_PLAYBACK,
                )
            } else {
                startForeground(NOTIFICATION_ID, notification)
            }
        } catch (err: SecurityException) {
            Log.w(TAG, "Failed to start voice call foreground service (SecurityException): ${err.message}", err)
            stopSelf()
            return START_NOT_STICKY
        } catch (err: IllegalStateException) {
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.S && err is ForegroundServiceStartNotAllowedException) {
                Log.w(TAG, "Foreground service start not allowed: ${err.message}", err)
            } else {
                Log.w(TAG, "Failed to start voice call foreground service: ${err.message}", err)
            }
            stopSelf()
            return START_NOT_STICKY
        }
        return START_NOT_STICKY
    }

    override fun onBind(intent: Intent?): IBinder? = null

    private fun ensureChannel() {
        val manager = getSystemService(NotificationManager::class.java)
        if (manager.getNotificationChannel(CHANNEL_ID) == null) {
            val channel = NotificationChannel(
                CHANNEL_ID,
                "实时语音通话",
                NotificationManager.IMPORTANCE_LOW,
            ).apply {
                description = "保持语音通话在后台与锁屏期间稳定运行"
            }
            manager.createNotificationChannel(channel)
        }
    }

    private fun buildNotification(): Notification {
        val openAppIntent = Intent(this, MainActivity::class.java).apply {
            flags = Intent.FLAG_ACTIVITY_SINGLE_TOP or Intent.FLAG_ACTIVITY_CLEAR_TOP
        }
        val contentIntent = PendingIntent.getActivity(
            this,
            NOTIFICATION_ID,
            openAppIntent,
            PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_IMMUTABLE,
        )
        return NotificationCompat.Builder(this, CHANNEL_ID)
            .setSmallIcon(android.R.drawable.ic_btn_speak_now)
            .setContentTitle("Agent Voice 实时通话中")
            .setContentText("点击返回通话界面，可随时开口打断")
            .setOngoing(true)
            .setContentIntent(contentIntent)
            .setPriority(NotificationCompat.PRIORITY_LOW)
            .build()
    }
}
