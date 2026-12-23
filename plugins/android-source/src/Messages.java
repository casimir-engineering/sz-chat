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
    static boolean connected;

    @Override public void onListenerConnected() {
        connected = true;
        if (Bridge.current() == null) getSystemService(NotificationManager.class).cancel(Bridge.STATUS);
        else Bridge.report("On");
    }

    @Override public void onListenerDisconnected() {
        connected = false;
        Bridge.stop(this, "Off · Notification access disconnected");
    }

    @Override public void onNotificationPosted(StatusBarNotification row, RankingMap ranks) {
        Bridge bridge = Bridge.current();
        if (bridge == null || row == null || !bridge.source.equals(row.getPackageName()) ||
                !bridge.source.equals(row.getOpPkg()) || row.getUid() != bridge.uid ||
                !Process.myUserHandle().equals(row.getUser())) return;
        try {
            if (!Bridge.access(this) || !Bridge.visible(this) || !bridge.sameApp(this)) {
                Bridge.stop(this, "Off · Check the selected app and permissions");
                return;
            }
            if (!Bridge.unlocked(this)) return;
            Ranking ranking = new Ranking();
            if (ranks == null || !ranks.getRanking(row.getKey(), ranking) || ranking.isSuspended() ||
                    ranking.getImportance() == NotificationManager.IMPORTANCE_NONE ||
                    ranking.getChannel() == null || ranking.getChannel().getLockscreenVisibility() == Notification.VISIBILITY_SECRET) return;
            Notification n = row.getNotification();
            if (!Notification.CATEGORY_MESSAGE.equals(n.category) || (n.visibility != Notification.VISIBILITY_PUBLIC && n.visibility != Notification.VISIBILITY_PRIVATE) ||
                    (n.flags & (Notification.FLAG_GROUP_SUMMARY | Notification.FLAG_ONGOING_EVENT |
                                Notification.FLAG_LOCAL_ONLY | Notification.FLAG_FOREGROUND_SERVICE)) != 0) return;
            Bundle extras = n.extras;
            if (extras == null || !MessagingStyle.class.getName().equals(extras.getString(Notification.EXTRA_TEMPLATE))) return;
            Parcelable[] entries = extras.getParcelableArray(Notification.EXTRA_MESSAGES);
            if (entries == null || entries.length == 0) return;
            // Never copy history, hidden older messages, URI attachments or local replies.
            List<MessagingStyle.Message> messages = MessagingStyle.Message.getMessagesFromBundleArray(
                new Parcelable[] {entries[entries.length - 1]});
            if (messages.size() != 1) return;
            MessagingStyle.Message m = messages.get(0);
            Person author = m.getSenderPerson();
            Person self = extras.getParcelable(Notification.EXTRA_MESSAGING_PERSON);
            if (author == null || author.isBot() || author.getName() == null || m.getDataMimeType() != null ||
                    m.getDataUri() != null || m.getText() == null) return;
            String sender = author.getName().toString();
            if (self != null && (sender.contentEquals(self.getName() == null ? "" : self.getName())
                    || (self.getKey() != null && self.getKey().equals(author.getKey())))) return;
            String text = m.getText().toString();
            String thread = extras.getCharSequence(Notification.EXTRA_CONVERSATION_TITLE, sender).toString();
            String visible = extras.getCharSequence(Notification.EXTRA_TEXT, "").toString();
            if (!Policy.accepts(bridge.since, System.currentTimeMillis(), row.getPostTime(), m.getTimestamp(),
                                thread, sender, text, visible)) return;
            String shortcut = n.getShortcutId();
            String tid = shortcut != null && !shortcut.isEmpty() ? bridge.crypto.id("thread", bridge.source, shortcut) :
                bridge.crypto.id("fallback", bridge.source, thread, String.valueOf(row.getTag()), String.valueOf(row.getId()));
            String event = bridge.crypto.id("event", bridge.source, tid, sender, text, Long.toString(m.getTimestamp()));
            if (!bridge.recent.first(event)) return;
            JSONObject frame = new JSONObject().put("source", bridge.source).put("event_id", event)
                .put("thread_id", tid).put("thread", thread).put("sender", sender).put("text", text)
                .put("timestamp_ms", m.getTimestamp());
            bridge.offer(bridge.crypto.seal(frame.toString().getBytes(StandardCharsets.UTF_8)));
        } catch (Exception invalid) {
            // Untrusted extras can be malformed. Never include their contents in logs.
            Bridge.stop(this, "Off · Couldn’t process a notification safely");
        }
    }
}
