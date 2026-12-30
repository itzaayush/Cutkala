package io.github.itzaayush.cutkala

import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.app.Service
import android.content.Context
import android.content.Intent
import android.content.pm.ServiceInfo
import android.os.IBinder
import android.os.PowerManager
import androidx.core.app.NotificationCompat
import androidx.core.app.ServiceCompat

/** Keeps the app running while it exports in the background. The export itself is in Rust. */
class ExportService : Service() {
    private var awake: PowerManager.WakeLock? = null

    override fun onBind(intent: Intent?): IBinder? = null

    override fun onStartCommand(intent: Intent?, flags: Int, startId: Int): Int {
        if (intent?.action == CANCEL) {
            MainActivity.nativeCancelExport()
            return START_NOT_STICKY
        }
        val label = intent?.getStringExtra("label") ?: "Export"
        ServiceCompat.startForeground(this, RUNNING, running(this, label, 0), ServiceInfo.FOREGROUND_SERVICE_TYPE_DATA_SYNC)
        up = true
        if (over) {
            stopSelf()
            return START_NOT_STICKY
        }
        if (awake == null) {
            awake = getSystemService(PowerManager::class.java)
                .newWakeLock(PowerManager.PARTIAL_WAKE_LOCK, "cutkala:export").apply { acquire(12 * 60 * 60 * 1000L) }
        }
        return START_NOT_STICKY
    }

    /** Android 15 allows six hours a day in the background, and closes an app that goes on. */
    override fun onTimeout(startId: Int, fgsType: Int) {
        MainActivity.nativeCancelExport()
        stopSelf()
    }

    override fun onDestroy() {
        up = false
        awake?.takeIf { it.isHeld }?.release()
        awake = null
        super.onDestroy()
    }

    companion object {
        const val RUNNING = 1
        const val DONE = 2
        private const val CANCEL = "cancel"
        private const val CHANNEL = "exports"

        /** All of this on the main thread. */
        private var up = false
        var over = false

        /** A service stopped before it showed its notification takes the app down: it ends itself then. */
        fun end(context: Context) {
            over = true
            if (up) context.stopService(Intent(context, ExportService::class.java))
        }

        fun channel(context: Context) {
            val manager = context.getSystemService(NotificationManager::class.java)
            manager.createNotificationChannel(NotificationChannel(CHANNEL, "Exports", NotificationManager.IMPORTANCE_LOW))
        }

        fun running(context: Context, label: String, percent: Int): Notification {
            val open = PendingIntent.getActivity(context, 0, Intent(context, MainActivity::class.java), PendingIntent.FLAG_IMMUTABLE)
            val stop = PendingIntent.getService(
                context, 1, Intent(context, ExportService::class.java).setAction(CANCEL), PendingIntent.FLAG_IMMUTABLE,
            )
            return NotificationCompat.Builder(context, CHANNEL)
                .setSmallIcon(R.drawable.ic_notification)
                .setContentTitle(label)
                .setContentText("$percent%")
                .setProgress(100, percent, percent == 0)
                .setOngoing(true)
                .setOnlyAlertOnce(true)
                .setContentIntent(open)
                .addAction(0, "Cancel", stop)
                .build()
        }

        fun ended(context: Context, title: String, text: String, open: PendingIntent?): Notification =
            NotificationCompat.Builder(context, CHANNEL)
                .setSmallIcon(R.drawable.ic_notification)
                .setContentTitle(title)
                .setContentText(text)
                .setAutoCancel(true)
                .apply { if (open != null) setContentIntent(open) }
                .build()
    }
}