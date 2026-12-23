package app.shenzhen.source;

import android.app.KeyguardManager;
import android.app.Notification;
import android.app.NotificationChannel;
import android.app.NotificationManager;
import android.app.PendingIntent;
import android.content.ComponentName;
import android.content.Context;
import android.content.Intent;
import android.content.pm.ApplicationInfo;
import android.content.pm.PackageInfo;
import android.content.pm.PackageManager;
import android.content.pm.Signature;
import android.os.Handler;
import android.os.Looper;
import android.os.PowerManager;
import android.os.UserManager;
import android.service.notification.NotificationListenerService;
import java.io.IOException;
import java.io.OutputStream;
import java.io.InputStream;
import java.net.HttpURLConnection;
import java.net.Proxy;
import java.net.URL;
import java.util.Arrays;
import java.util.concurrent.ArrayBlockingQueue;
import java.util.concurrent.ThreadPoolExecutor;
import java.util.concurrent.TimeUnit;

/** A single explicitly selected package per bridge key. All configuration is process-local. */
final class Bridge {
    static final int STATUS = 7001;
    private static final String CHANNEL = "forwarding";
    private static volatile Bridge active;
    static Runnable changed;
    static String status = "Off";
    private static final Handler main = new Handler(Looper.getMainLooper());
    private final ThreadPoolExecutor worker = new ThreadPoolExecutor(1, 1, 0, TimeUnit.SECONDS,
        new ArrayBlockingQueue<>(128));
    private volatile HttpURLConnection connection;
    final Context app;
    final boolean includeRecent;
    final Replies replies;
    final Envelope crypto;
    final Policy.Recent recent = new Policy.Recent();
    final long since = System.currentTimeMillis();
    final String source, appName;
    final int uid;
    final Signature[] signer;

    static Bridge current() { return active; }

    private Bridge(Context app, PackageInfo selected, Envelope crypto, boolean recent, boolean allowReplies) {
        this.app = app;
        source = selected.packageName;
        String label = selected.applicationInfo.loadLabel(app.getPackageManager()).toString();
        appName = Policy.text(label, 80) && !label.contains("\n") && !label.contains("\t") ? label : null;
        uid = selected.applicationInfo.uid;
        signer = selected.signingInfo.getApkContentsSigners();
        this.crypto = crypto;
        includeRecent = recent;
        replies = allowReplies ? new Replies(this) : null;
    }

    static boolean eligible(Context context, ApplicationInfo app) {
        return app.enabled && !app.packageName.equals(context.getPackageName()) &&
            !app.packageName.equals("app.shenzhen.messenger") &&
            (app.flags & (ApplicationInfo.FLAG_SYSTEM | ApplicationInfo.FLAG_UPDATED_SYSTEM_APP)) == 0;
    }

    private static PackageInfo info(Context context, String name) throws PackageManager.NameNotFoundException {
        PackageInfo p = context.getPackageManager().getPackageInfo(name, PackageManager.GET_SIGNING_CERTIFICATES);
        if (!eligible(context, p.applicationInfo) || p.signingInfo == null ||
                p.signingInfo.getApkContentsSigners().length == 0) throw new SecurityException();
        return p;
    }

    boolean sameApp(Context context) throws PackageManager.NameNotFoundException {
        PackageInfo p = info(context, source);
        return p.applicationInfo.uid == uid && Arrays.equals(signer, p.signingInfo.getApkContentsSigners());
    }

    static ComponentName listener(Context context) { return new ComponentName(context, Messages.class); }

    static boolean access(Context context) {
        return context.getSystemService(NotificationManager.class).isNotificationListenerAccessGranted(listener(context))
            && !context.getSystemService(UserManager.class).isManagedProfile();
    }

    static boolean unlocked(Context context) {
        KeyguardManager lock = context.getSystemService(KeyguardManager.class);
        return !lock.isDeviceLocked() && !lock.isKeyguardLocked() &&
            context.getSystemService(PowerManager.class).isInteractive();
    }

    static boolean visible(Context context) {
        NotificationManager nm = context.getSystemService(NotificationManager.class);
        NotificationChannel channel = nm.getNotificationChannel(CHANNEL);
        return nm.areNotificationsEnabled() && (channel == null || channel.getImportance() != NotificationManager.IMPORTANCE_NONE);
    }

    static void start(Context context, String source, String key, boolean recent, boolean replies) throws Exception {
        if (active != null || !access(context) || !visible(context)) throw new SecurityException();
        Context app = context.getApplicationContext();
        PackageInfo selected = info(app, source);
        Bridge next = new Bridge(app, selected, new Envelope(key), recent, replies);
        NotificationManager nm = app.getSystemService(NotificationManager.class);
        NotificationChannel channel = new NotificationChannel(CHANNEL, "Forwarding status", NotificationManager.IMPORTANCE_LOW);
        channel.setSound(null, null);
        channel.enableVibration(false);
        nm.createNotificationChannel(channel);
        PendingIntent stop = PendingIntent.getBroadcast(app, 0, new Intent(app, Stop.class), PendingIntent.FLAG_IMMUTABLE);
        PendingIntent open = PendingIntent.getActivity(app, 0, new Intent(app, SourceActivity.class), PendingIntent.FLAG_IMMUTABLE);
        Notification indicator = new Notification.Builder(app, CHANNEL)
            .setContentTitle("SZ Chat source is on").setContentText(replies ? "Forwarding previews · Replies allowed" : "Forwarding selected message previews")
            .setSmallIcon(android.R.drawable.stat_notify_chat).setContentIntent(open).setDeleteIntent(stop)
            .setLocalOnly(true).setOngoing(true).setOnlyAlertOnce(true)
            .addAction(new Notification.Action.Builder(null, "Stop", stop).build()).build();
        active = next;
        try {
            nm.notify(STATUS, indicator);
            if (Messages.instance == null) {
                NotificationListenerService.requestRebind(listener(app));
                report("Connecting…");
            } else Messages.instance.begin(next);
        } catch (RuntimeException error) {
            stop(app, "Couldn’t start. Check permissions.");
            throw error;
        }
    }

    static void report(String label) {
        status = label;
        if (changed != null) changed.run();
    }

    static void stop(Context context, String label) {
        Bridge previous = active;
        active = null;
        if (previous != null) {
            previous.worker.shutdownNow();
            if (previous.replies != null) previous.replies.stop();
            previous.crypto.erase();
            HttpURLConnection pending = previous.connection;
            if (pending != null) pending.disconnect();
        }
        context.getSystemService(NotificationManager.class).cancel(STATUS);
        report(label);
    }

    boolean allowed() {
        if (active != this || Messages.instance == null || !access(app) || !visible(app) || !unlocked(app)) return false;
        try { return sameApp(app); }
        catch (PackageManager.NameNotFoundException removed) { return false; }
    }

    // Only ciphertext enters the bounded worker queue.
    void offer(byte[] frame) {
        worker.execute(() -> {
            boolean accepted;
            try { accepted = Delivery.send(frame, this::allowed, bytes -> post("events", bytes, null)); }
            catch (RuntimeException failure) { accepted = false; }
            reportResult(accepted ? "On · Last preview accepted" : "On · Preview not delivered. Check the bridge.");
        });
    }

    int post(String path, byte[] frame, byte[][] response) throws IOException {
        HttpURLConnection http = (HttpURLConnection)new URL("http://127.0.0.1:38473/v1/" + path)
            .openConnection(Proxy.NO_PROXY);
        boolean event = path.equals("events");
        if (event) connection = http;
        else replies.connection = http;
        try {
            if (active != this) return -1;
            http.setInstanceFollowRedirects(false);
            http.setUseCaches(false);
            http.setConnectTimeout(900);
            http.setReadTimeout(response == null ? 1800 : 18000);
            http.setRequestMethod("POST");
            http.setRequestProperty("Content-Type", "application/octet-stream");
            http.setFixedLengthStreamingMode(frame.length);
            http.setDoOutput(true);
            try (OutputStream out = http.getOutputStream()) {
                if (!allowed()) return -1;
                out.write(frame);
            }
            int status = http.getResponseCode();
            if (response != null && status == 200) {
                try (InputStream in = http.getInputStream()) { response[0] = Envelope.bounded(in); }
            }
            return status;
        } finally {
            if (event) connection = null;
            else replies.connection = null;
            http.disconnect();
        }
    }

    private void reportResult(String message) {
        main.post(() -> { if (active == this) report(message); });
    }
}
