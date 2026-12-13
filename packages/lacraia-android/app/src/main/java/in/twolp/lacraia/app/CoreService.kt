package `in`.twolp.lacraia.app

import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.app.Service
import android.content.Intent
import android.content.pm.ServiceInfo
import android.os.Build
import android.os.IBinder
import androidx.core.app.NotificationCompat

/**
 * ForegroundService (mediaPlayback) que hospeda o core Rust embarcado.
 *
 * O core roda aqui, não na Activity: sobrevive à troca de tela e à tela
 * bloqueada, e morre junto do serviço (`onDestroy` chama o stop do JNI).
 * Ticket #91.
 */
class CoreService : Service() {

    @Volatile
    private var startThread: Thread? = null

    override fun onBind(intent: Intent?): IBinder? = null

    override fun onCreate() {
        super.onCreate()
        createNotificationChannel()
        val notification = buildNotification()
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q) {
            startForeground(
                NOTIFICATION_ID,
                notification,
                ServiceInfo.FOREGROUND_SERVICE_TYPE_MEDIA_PLAYBACK
            )
        } else {
            startForeground(NOTIFICATION_ID, notification)
        }
    }

    override fun onStartCommand(intent: Intent?, flags: Int, startId: Int): Int {
        val running = try {
            CoreBridge.isRunning()
        } catch (_: Throwable) {
            // Build sem a .so nativa (lacraia-jni): encerra o serviço em vez
            // de derrubar o app; a Activity mostra a falha do /health.
            stopSelf()
            return START_NOT_STICKY
        }
        if (!running && startThread?.isAlive != true) {
            val filesDir = applicationContext.filesDir.absolutePath
            val cacheDir = applicationContext.cacheDir.absolutePath
            val masterKey = CoreKeyStore.getOrCreate(applicationContext)
            startThread = Thread({
                CoreBridge.nativeStart(filesDir, cacheDir, CoreBridge.CORE_PORT, masterKey)
            }, "lacraia-core-start").apply { start() }
        }
        return START_STICKY
    }

    override fun onDestroy() {
        // Stop limpo do core ao encerrar o serviço; o próximo start sobe
        // um processo nativo novo sobre os mesmos diretórios.
        Thread({
            try {
                CoreBridge.nativeStop()
            } catch (_: Throwable) {
                // Biblioteca nativa ausente (build sem a .so): nada a parar.
            }
        }, "lacraia-core-stop").start()
        super.onDestroy()
    }

    private fun createNotificationChannel() {
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O) {
            val channel = NotificationChannel(
                CHANNEL_ID,
                getString(R.string.core_channel_name),
                NotificationManager.IMPORTANCE_LOW
            ).apply {
                description = getString(R.string.core_channel_description)
            }
            getSystemService(NotificationManager::class.java)?.createNotificationChannel(channel)
        }
    }

    private fun buildNotification(): Notification {
        val openIntent = PendingIntent.getActivity(
            this,
            0,
            Intent(this, MainActivity::class.java),
            PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_IMMUTABLE
        )
        return NotificationCompat.Builder(this, CHANNEL_ID)
            .setContentTitle(getString(R.string.core_notification_title))
            .setContentText(getString(R.string.core_notification_text))
            .setSmallIcon(android.R.drawable.ic_media_play)
            .setContentIntent(openIntent)
            .setOngoing(true)
            .build()
    }

    companion object {
        private const val CHANNEL_ID = "lacraia_core"
        private const val NOTIFICATION_ID = 2011
    }
}
