package app.netfuse;

import android.app.Notification;
import android.app.NotificationChannel;
import android.app.NotificationManager;
import android.app.PendingIntent;
import android.app.Service;
import android.content.Context;
import android.content.Intent;
import android.content.pm.ServiceInfo;
import android.media.MediaScannerConnection;
import android.net.wifi.WifiManager;
import android.os.Build;
import android.os.Handler;
import android.os.IBinder;
import android.os.Looper;
import android.os.PowerManager;
import org.json.JSONArray;
import org.json.JSONObject;

/** Keeps downloads going, with a notification, when the app is not on screen. */
public final class DownloadService extends Service {
    private static final int RUNNING = 1, ENDED = 2;
    private final Handler handler = new Handler(Looper.getMainLooper());
    private final Runnable tick = this::tick;
    private PowerManager.WakeLock awake;
    private WifiManager.WifiLock wifi;
    private long job = -1, lastBytes;
    private double speed;

    @Override public IBinder onBind(Intent i) {
        return null;
    }

    @Override public void onCreate() {
        Core.init(this);
        if (Build.VERSION.SDK_INT >= 26) {
            NotificationManager m = getSystemService(NotificationManager.class);
            m.createNotificationChannel(new NotificationChannel("running", "Running downloads", NotificationManager.IMPORTANCE_LOW));
            m.createNotificationChannel(new NotificationChannel("ended", "Finished downloads", NotificationManager.IMPORTANCE_DEFAULT));
        }
        awake = ((PowerManager) getSystemService(Context.POWER_SERVICE)).newWakeLock(PowerManager.PARTIAL_WAKE_LOCK, "downdelta:download");
        awake.acquire();
        wifi = ((WifiManager) getApplicationContext().getSystemService(Context.WIFI_SERVICE)).createWifiLock(WifiManager.WIFI_MODE_FULL_HIGH_PERF, "downdelta:download");
        wifi.acquire();
        Net.setBusy(true);
    }

    @Override public int onStartCommand(Intent i, int flags, int id) {
        Notification n = running("DownDelta", "Starting", 0, true);
        if (Build.VERSION.SDK_INT >= 29) startForeground(RUNNING, n, ServiceInfo.FOREGROUND_SERVICE_TYPE_DATA_SYNC);
        else startForeground(RUNNING, n);
        if (i != null && i.hasExtra("pause")) Core.send("pause", i.getLongExtra("pause", 0), "");
        handler.removeCallbacks(tick);
        tick();
        return START_NOT_STICKY;
    }

    @Override public void onDestroy() {
        handler.removeCallbacks(tick);
        Net.setBusy(false);
        wifi.release();
        awake.release();
    }

    private void tick() {
        JSONObject s = Core.see();
        JSONArray links = s.optJSONArray("links"), entries = s.optJSONArray("entries");
        long bytes = 0;
        for (int i = 0; i < links.length(); i++) bytes += links.optJSONObject(i).optLong("bytes");
        speed = speed * 0.5 + (lastBytes == 0 ? 0 : bytes - lastBytes) * 0.5;
        lastBytes = bytes;
        JSONObject j = s.optJSONObject("job");
        long now = j == null ? -1 : j.optLong("id");
        if (job != -1 && job != now) ended(find(entries, job));
        job = now;
        if (j == null) {
            stopForeground(true);
            stopSelf();
            return;
        }
        JSONObject e = find(entries, now);
        if (e != null) {
            String text = Words.progress(e, speed) + (speed > 0 ? ", " + Words.speed(speed, s.optBoolean("mbps")) + " " + Words.unit(s.optBoolean("mbps")) : "");
            getSystemService(NotificationManager.class).notify(RUNNING, running(e.optString("name"), text,
                    (int) (e.optDouble("done") * 1000 / Math.max(1, e.optLong("total"))), e.optLong("total") == 0));
        }
        handler.postDelayed(tick, 1000);
    }

    static JSONObject find(JSONArray entries, long id) {
        for (int i = 0; i < entries.length(); i++) if (entries.optJSONObject(i).optLong("id") == id) return entries.optJSONObject(i);
        return null;
    }

    private void ended(JSONObject e) {
        if (e == null) return;
        boolean done = e.optString("state").equals("done");
        // Makes the file show up in galleries and file managers.
        if (done) MediaScannerConnection.scanFile(this, new String[] {e.optString("path")}, null, null);
        if (!done && !e.optString("state").equals("failed")) return;
        getSystemService(NotificationManager.class).notify(ENDED, builder("ended")
                .setContentTitle(e.optString("name")).setContentText(done ? "Downloaded, " + Words.state(e) : Words.state(e)).setAutoCancel(true).build());
    }

    private Notification running(String title, String text, int progress, boolean unknown) {
        Notification.Builder b = builder("running").setContentTitle(title).setContentText(text).setOngoing(true).setOnlyAlertOnce(true).setProgress(1000, progress, unknown);
        if (job != -1) {
            Intent pause = new Intent(this, DownloadService.class).putExtra("pause", job);
            b.addAction(new Notification.Action.Builder(null, "Pause", PendingIntent.getService(this, 1, pause, PendingIntent.FLAG_UPDATE_CURRENT | PendingIntent.FLAG_IMMUTABLE)).build());
        }
        return b.build();
    }

    @SuppressWarnings("deprecation")
    private Notification.Builder builder(String channel) {
        Notification.Builder b = Build.VERSION.SDK_INT >= 26 ? new Notification.Builder(this, channel) : new Notification.Builder(this);
        Intent open = new Intent(this, MainActivity.class);
        return b.setSmallIcon(R.drawable.notify).setColor(Look.NOTIFICATION).setContentIntent(PendingIntent.getActivity(this, 0, open, PendingIntent.FLAG_IMMUTABLE));
    }
}
