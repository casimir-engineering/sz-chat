package app.shenzhen.source;

import android.app.Notification;
import android.app.Notification.MessagingStyle;
import android.app.NotificationManager;
import android.app.Person;
import android.os.Bundle;
import android.os.Parcelable;
import android.os.Process;
import android.service.notification.NotificationListenerService;
import android.service.notification.StatusBarNotification;
import java.nio.charset.StandardCharsets;
import java.util.List;
import org.json.JSONObject;

public final class Messages extends NotificationListenerService {
    static volatile Messages instance;
    enum Mode { NEW, IMPORT, RECHECK }

    @Override public void onListenerConnected() {
        instance = this;
        if (Bridge.current() == null) getSystemService(NotificationManager.class).cancel(Bridge.STATUS);
        else begin(Bridge.current());
    }

    void begin(Bridge bridge) {
        Bridge.report("On");
        if (bridge.replies != null) bridge.replies.start();
        if (!bridge.includeRecent || !bridge.allowed()) return;
        StatusBarNotification[] active = getActiveNotifications();
        if (active == null) return;
        RankingMap ranks = getCurrentRanking();
        int remaining = 96;
        for (StatusBarNotification row : active) {
            if (remaining <= 0 || Bridge.current() != bridge) break;
            remaining -= read(row, ranks, true, remaining);
        }
    }

    @Override public void onDestroy() {
        if (instance == this) onListenerDisconnected();
        super.onDestroy();
    }

    @Override public void onListenerDisconnected() {
        if (instance != this) return;
        instance = null;
        Bridge.stop(this, "Off · Notification access disconnected");
    }

    @Override public void onNotificationRemoved(StatusBarNotification row, RankingMap ranks, int reason) {
        Bridge bridge = Bridge.current();
        if (bridge != null && bridge.replies != null && row != null) bridge.replies.forget(row.getKey());
    }

    @Override public void onNotificationPosted(StatusBarNotification row, RankingMap ranks) {
        read(row, ranks, false, 25);
    }

    private boolean matches(Bridge bridge, StatusBarNotification row) {
        return row != null && bridge.source.equals(row.getPackageName()) && bridge.source.equals(row.getOpPkg())
                && row.getUid() == bridge.uid && Process.myUserHandle().equals(row.getUser());
    }

    static final class Preview {
        final String threadId, eventId, thread, sender, text;
        final long sent;
        Preview(Bridge bridge, StatusBarNotification row, String thread, String sender, String text, long sent)
                throws Exception {
            this.thread = thread;
            this.sender = sender;
            this.text = text;
            this.sent = sent;
            String shortcut = row.getNotification().getShortcutId();
            threadId = shortcut != null && !shortcut.trim().isEmpty() ? bridge.crypto.id("thread", bridge.source, shortcut) :
                bridge.crypto.id("fallback", bridge.source, thread, String.valueOf(row.getTag()), String.valueOf(row.getId()));
            eventId = bridge.crypto.id("event", bridge.source, threadId, sender, text, Long.toString(sent));
        }
        void send(Bridge bridge, boolean canReply) throws Exception {
            JSONObject frame = new JSONObject().put("source", bridge.source).put("event_id", eventId)
                .put("thread_id", threadId).put("thread", thread).put("sender", sender).put("text", text)
                .put("timestamp_ms", sent);
            if (canReply) frame.put("can_reply", true);
            if (bridge.appName != null) frame.put("app_name", bridge.appName);
            bridge.offer(bridge.crypto.seal(frame.toString().getBytes(StandardCharsets.UTF_8)));
        }
    }

    // The newest incoming message must match Android's visible text even when importing.
    Preview latest(Bridge bridge, StatusBarNotification row, RankingMap ranks, Mode mode) throws Exception {
        if (!matches(bridge, row)) return null;
        Ranking ranking = new Ranking();
        if (ranks == null || !ranks.getRanking(row.getKey(), ranking) || ranking.isSuspended() ||
                ranking.getImportance() == NotificationManager.IMPORTANCE_NONE ||
                ranking.getChannel() == null || ranking.getChannel().getLockscreenVisibility() == Notification.VISIBILITY_SECRET) return null;
        Notification n = row.getNotification();
        if (!Notification.CATEGORY_MESSAGE.equals(n.category) || (n.visibility != Notification.VISIBILITY_PUBLIC && n.visibility != Notification.VISIBILITY_PRIVATE) ||
                (n.flags & (Notification.FLAG_GROUP_SUMMARY | Notification.FLAG_ONGOING_EVENT |
                            Notification.FLAG_LOCAL_ONLY | Notification.FLAG_FOREGROUND_SERVICE)) != 0) return null;
        Bundle extras = n.extras;
        if (extras == null || !MessagingStyle.class.getName().equals(extras.getString(Notification.EXTRA_TEMPLATE))) return null;
        Parcelable[] entries = extras.getParcelableArray(Notification.EXTRA_MESSAGES);
        if (entries == null || entries.length == 0 || entries.length > 25) return null;
        return parse(bridge, row, entries[entries.length - 1], null, mode);
    }

    private Preview parse(Bridge bridge, StatusBarNotification row, Parcelable entry, Preview newest,
                          Mode mode) throws Exception {
        Bundle extras = row.getNotification().extras;
        List<MessagingStyle.Message> messages = MessagingStyle.Message.getMessagesFromBundleArray(new Parcelable[]{entry});
        if (messages.size() != 1) return null;
        MessagingStyle.Message m = messages.get(0);
        Person author = m.getSenderPerson();
        Person self = extras.getParcelable(Notification.EXTRA_MESSAGING_PERSON);
        if (author == null || author.isBot() || author.getName() == null || m.getDataMimeType() != null ||
                m.getDataUri() != null || m.getText() == null) return null;
        String sender = author.getName().toString();
        if (self != null && (sender.contentEquals(self.getName() == null ? "" : self.getName())
                || (self.getKey() != null && self.getKey().equals(author.getKey())))) return null;
        String text = m.getText().toString();
        String thread = extras.getCharSequence(Notification.EXTRA_CONVERSATION_TITLE, sender).toString();
        long sent = m.getTimestamp(), now = System.currentTimeMillis();
        if (newest == null) {
            String visible = extras.getCharSequence(Notification.EXTRA_TEXT, "").toString();
            if (mode == Mode.RECHECK ? !Policy.visible(thread, sender, text, visible)
                    : !Policy.accepts(bridge.since, now, row.getPostTime(), sent, thread, sender, text, visible, mode == Mode.IMPORT))
                return null;
        } else if (!bridge.includeRecent || !newest.thread.equals(thread) || sent > newest.sent ||
                   sent < now - Policy.DAY || !Policy.text(sender, 120) || !Policy.text(text, 3000)) return null;
        return new Preview(bridge, row, thread, sender, text, sent);
    }

    private int read(StatusBarNotification row, RankingMap ranks, boolean importing, int budget) {
        Bridge bridge = Bridge.current();
        if (bridge == null || row == null) return 0;
        if (bridge.replies != null) bridge.replies.forget(row.getKey());
        if (!matches(bridge, row)) return 0;
        try {
            if (!Bridge.access(this) || !Bridge.visible(this) || !bridge.sameApp(this)) {
                Bridge.stop(this, "Off · Check the selected app and permissions");
                return 0;
            }
            if (!Bridge.unlocked(this)) return 0;
            Preview newest = latest(bridge, row, ranks, importing ? Mode.IMPORT : Mode.NEW);
            if (newest == null || !bridge.recent.first(newest.eventId)) return 0;
            int count = 1;
            // Only current expanded messages with a stable conversation. Never read
            // EXTRA_HISTORIC_MESSAGES, cancelled notifications or attachment URIs.
            String shortcut = row.getNotification().getShortcutId();
            if (bridge.includeRecent && shortcut != null && !shortcut.trim().isEmpty()) {
                Parcelable[] entries = row.getNotification().extras.getParcelableArray(Notification.EXTRA_MESSAGES);
                for (int i = Math.max(0, entries.length - budget); i < entries.length - 1; i++) {
                    Preview prior = parse(bridge, row, entries[i], newest, Mode.IMPORT);
                    if (prior == null || !bridge.recent.first(prior.eventId)) continue;
                    prior.send(bridge, false);
                    count++;
                }
            }
            boolean canReply = bridge.replies != null && shortcut != null && !shortcut.trim().isEmpty()
                && bridge.replies.bind(row, newest, getActiveNotifications());
            newest.send(bridge, canReply);
            return count;
        } catch (Exception invalid) {
            // Untrusted extras can be malformed. Never include their contents in logs.
            Bridge.stop(this, "Off · Couldn’t process a notification safely");
            return 0;
        }
    }
}
