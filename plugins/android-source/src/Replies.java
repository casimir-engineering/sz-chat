package app.shenzhen.source;

import android.app.Notification;
import android.app.PendingIntent;
import android.app.RemoteInput;
import android.content.Context;
import android.content.Intent;
import android.content.SharedPreferences;
import android.os.Bundle;
import android.os.Handler;
import android.os.Looper;
import android.os.Process;
import android.service.notification.StatusBarNotification;
import android.util.JsonReader;
import android.util.JsonToken;
import java.io.StringReader;
import java.net.HttpURLConnection;
import java.nio.ByteBuffer;
import java.nio.charset.StandardCharsets;
import java.util.HashMap;
import java.util.Map;
import java.util.UUID;
import java.util.concurrent.Executors;
import java.util.concurrent.FutureTask;
import java.util.concurrent.ScheduledExecutorService;
import java.util.concurrent.TimeUnit;
import org.json.JSONObject;

/** Single-use active targets live only on the listener's main thread. */
final class Replies {
    private static final class Target {
        final String thread, event;
        final long posted;
        final PendingIntent intent;
        Target(String thread, String event, long posted, PendingIntent intent) {
            this.thread = thread;
            this.event = event;
            this.posted = posted;
            this.intent = intent;
        }
    }
    private final Map<String,Target> targets = new HashMap<>();
    private final ScheduledExecutorService worker = Executors.newSingleThreadScheduledExecutor();
    private final Bridge bridge;
    volatile HttpURLConnection connection;

    Replies(Bridge bridge) { this.bridge = bridge; }

    void start() { worker.scheduleWithFixedDelay(this::poll, 0, 750, TimeUnit.MILLISECONDS); }

    void stop() {
        targets.clear();
        worker.shutdownNow();
        HttpURLConnection http = connection;
        if (http != null) http.disconnect();
    }

    void forget(String key) { targets.remove(key); }

    // Never infer the destination from a display name, package alone, or notification ID.
    private Notification.Action action(StatusBarNotification row, StatusBarNotification[] active) {
        Notification n = row.getNotification();
        String shortcut = n.getShortcutId();
        if (shortcut == null || shortcut.trim().isEmpty() || n.actions == null || active == null) return null;
        Notification.Action candidate = null;
        for (Notification.Action a : n.actions) {
            if (a == null || a.getSemanticAction() != Notification.Action.SEMANTIC_ACTION_REPLY) continue;
            if (candidate != null) return null;
            candidate = a;
        }
        if (candidate == null || candidate.isAuthenticationRequired() || candidate.isContextual()) return null;
        RemoteInput[] inputs = candidate.getRemoteInputs();
        if (inputs == null || inputs.length != 1 || !inputs[0].getAllowFreeFormInput()
                || !inputs[0].getAllowedDataTypes().isEmpty() || inputs[0].getResultKey().isEmpty()
                || candidate.getDataOnlyRemoteInputs() != null) return null;
        PendingIntent p = candidate.actionIntent;
        if (p == null || p.isImmutable() || !(p.isBroadcast() || p.isService())
                || p.getCreatorUid() != bridge.uid || !bridge.source.equals(p.getCreatorPackage())
                || !Process.myUserHandle().equals(p.getCreatorUserHandle())) return null;
        boolean found = false;
        for (StatusBarNotification other : active) {
            if (!bridge.source.equals(other.getPackageName()) || !Process.myUserHandle().equals(other.getUser())) continue;
            if (row.getKey().equals(other.getKey())) {
                if (found || row.getPostTime() != other.getPostTime()) return null;
                found = true;
                continue;
            }
            Notification sibling = other.getNotification();
            if (shortcut.equals(sibling.getShortcutId())) return null;
            if (sibling.actions != null) for (Notification.Action a : sibling.actions)
                if (a != null && p.equals(a.actionIntent)) return null;
        }
        return found ? candidate : null;
    }

    boolean bind(StatusBarNotification row, Messages.Preview preview, StatusBarNotification[] active) {
        Notification.Action a = action(row, active);
        if (a == null || targets.size() >= 128) return false;
        targets.put(row.getKey(), new Target(preview.threadId, preview.eventId, row.getPostTime(), a.actionIntent));
        return true;
    }

    private String submit(String thread, String event, String text, long sent) throws Exception {
        Messages listener = Messages.instance;
        if (listener == null || !bridge.allowed() || !fresh(sent)) return "expired";
        String key = null;
        for (Map.Entry<String,Target> entry : targets.entrySet()) {
            Target t = entry.getValue();
            if (!t.thread.equals(thread) || !t.event.equals(event)) continue;
            if (key != null) return "expired";
            key = entry.getKey();
        }
        if (key == null) return "expired";
        Target target = targets.remove(key);
        StatusBarNotification[] active = listener.getActiveNotifications();
        if (active == null) return "expired";
        for (StatusBarNotification row : active) {
            if (!row.getKey().equals(key) || row.getPostTime() != target.posted) continue;
            Messages.Preview current = listener.latest(bridge, row, listener.getCurrentRanking(), Messages.Mode.RECHECK);
            if (current == null || !current.threadId.equals(thread) || !current.eventId.equals(event)) return "expired";
            Notification.Action action = action(row, active);
            if (action == null || !target.intent.equals(action.actionIntent)) return "expired";
            RemoteInput[] inputs = action.getRemoteInputs();
            Bundle results = new Bundle();
            results.putCharSequence(inputs[0].getResultKey(), text);
            Intent fill = new Intent();
            RemoteInput.addResultsToIntent(inputs, fill, results);
            RemoteInput.setResultsSource(fill, RemoteInput.SOURCE_FREE_FORM_INPUT);
            if (!bridge.allowed() || !fresh(sent)) return "expired";
            action.actionIntent.send(bridge.app, 0, fill);
            return "submitted";
        }
        return "expired";
    }

    private boolean fresh(long sent) {
        long now = System.currentTimeMillis();
        return sent >= bridge.since && sent >= now - 300_000 && sent <= now + 30_000;
    }

    // Commit a keyed digest before dispatch. A crash or uncertain send never triggers a resend.
    private boolean reserve(String replyId) throws Exception {
        SharedPreferences seen = bridge.app.getSharedPreferences("submitted", Context.MODE_PRIVATE);
        String hash = bridge.crypto.id("reply", bridge.source, replyId);
        if (seen.contains(hash)) return false;
        long now = System.currentTimeMillis();
        SharedPreferences.Editor edit = seen.edit();
        int count = 0;
        for (Map.Entry<String,?> entry : seen.getAll().entrySet()) {
            if ((Long)entry.getValue() < now - 7 * 86_400_000L) edit.remove(entry.getKey());
            else count++;
        }
        return count < 4096 && edit.putLong(hash, now).commit();
    }

    private void poll() {
        try {
            if (!bridge.allowed()) return;
            String poll = UUID.randomUUID().toString().replace("-", "");
            byte[] request = seal(new JSONObject().put("poll_id", poll));
            byte[][] response = new byte[1][];
            if (bridge.post("replies", request, response) != 200 || !bridge.allowed()) return;
            String raw = StandardCharsets.UTF_8.newDecoder().decode(ByteBuffer.wrap(bridge.crypto.open(response[0]))).toString();
            Map<String,String> values = new HashMap<>();
            long timestamp = -1;
            try (JsonReader r = new JsonReader(new StringReader(raw))) {
                r.beginObject();
                while (r.hasNext()) {
                    String key = r.nextName();
                    if (key.equals("timestamp_ms")) {
                        if (timestamp != -1 || r.peek() != JsonToken.NUMBER) return;
                        String number = r.nextString();
                        if (!number.matches("[0-9]{13}")) return;
                        timestamp = Long.parseLong(number);
                    } else if (r.peek() != JsonToken.STRING || values.put(key, r.nextString()) != null) return;
                }
                r.endObject();
                if (r.peek() != JsonToken.END_DOCUMENT) return;
            }
            final long sent = timestamp;
            String id = values.get("reply_id"), event = values.get("event_id");
            String thread = values.get("thread_id"), text = values.get("text");
            if (sent == -1 || values.size() != 6 || !poll.equals(values.get("poll_id"))
                    || !bridge.source.equals(values.get("source")) || id == null || !id.matches("[0-9a-f]{32}")
                    || thread == null || !thread.matches("[0-9a-f]{64}")
                    || event == null || !event.matches("[0-9a-f]{64}") || text == null || !bridge.allowed()) return;
            String status = "expired";
            if (!Policy.text(text, 3000)) status = "failed";
            else if (fresh(sent) && reserve(id)) {
                FutureTask<String> task = new FutureTask<>(() -> submit(thread, event, text, sent));
                if (!new Handler(Looper.getMainLooper()).post(task)) return;
                try { status = task.get(); }
                catch (java.util.concurrent.ExecutionException invalid) { status = "failed"; }
            }
            if (!bridge.allowed()) return;
            byte[] result = seal(new JSONObject().put("reply_id", id).put("status", status));
            Delivery.send(result, bridge::allowed, bytes -> bridge.post("results", bytes, null));
        } catch (Exception ignored) {
            // An invalid response, stopped session or uncertain dispatch cannot authorize a retry.
        }
    }

    private byte[] seal(JSONObject json) throws Exception {
        json.put("source", bridge.source).put("timestamp_ms", System.currentTimeMillis());
        return bridge.crypto.seal(json.toString().getBytes(StandardCharsets.UTF_8));
    }
}
