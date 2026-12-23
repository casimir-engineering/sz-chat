package test.szchat.synthetic;

import android.app.*;
import android.os.Bundle;
import android.content.Intent;
import android.widget.TextView;

public final class Sample extends Activity {
    @Override public void onCreate(Bundle bundle) {
        super.onCreate(bundle);
        String mode = getIntent().getStringExtra("mode");
        if (mode == null) mode = "message";
        NotificationManager nm = getSystemService(NotificationManager.class);
        if ("verify".equals(mode)) {
            TextView ui = new TextView(this);
            ui.setText("Replies " + getSharedPreferences("test", MODE_PRIVATE).getString("received", "none"));
            setContentView(ui);
            return;
        }
        if ("dismiss".equals(mode) || "clear".equals(mode)) {
            if ("clear".equals(mode)) nm.cancelAll();
            else nm.cancel(32);
            finish();
            return;
        }
        if ("wrongowner".equals(mode)) {
            Intent forwarded = new Intent().setClassName("test.szchat.synthetic", "test.szchat.synthetic.Sample")
                .putExtra("mode", "foreign").putExtra("pi", reply("A", false));
            startActivity(forwarded);
            finish();
            return;
        }
        NotificationChannel channel = new NotificationChannel("fixtures", "Silent synthetic fixtures", NotificationManager.IMPORTANCE_LOW);
        channel.setSound(null, null);
        channel.enableVibration(false);
        nm.createNotificationChannel(channel);
        Notification.Builder n = new Notification.Builder(this, channel.getId()).setSmallIcon(android.R.drawable.ic_dialog_info)
            .setCategory(Notification.CATEGORY_MESSAGE).setVisibility(Notification.VISIBILITY_PUBLIC);
        String text = "Hello from the test room";
        int id = 17;
        if (mode.matches("alpha|beta|replace|foreign|readonly|unstable|shared|ambiguous|history")) {
            String destination = mode.equals("beta") || mode.equals("shared") ? "B" : "A";
            id = destination.equals("A") ? 31 : 32;
            if (!mode.equals("unstable")) n.setShortcutId("fixture-" + destination);
            PendingIntent pi = mode.equals("foreign") ? getIntent().getParcelableExtra("pi") :
                reply(mode.equals("shared") ? "A" : destination, mode.equals("readonly"));
            Notification.Action action = new Notification.Action.Builder(null, "Reply", pi)
                .setSemanticAction(Notification.Action.SEMANTIC_ACTION_REPLY)
                .addRemoteInput(new RemoteInput.Builder("message").build()).build();
            n.addAction(action);
            if (mode.equals("ambiguous")) n.addAction(action);
            text = "Incoming " + mode;
        }
        if (mode.equals("code")) text = "Verification code 123456";
        if (mode.equals("hidden")) text = "Message content hidden";
        if (mode.equals("secret")) n.setVisibility(Notification.VISIBILITY_SECRET);
        if (mode.equals("category")) n.setCategory(Notification.CATEGORY_EMAIL);
        if (mode.equals("summary")) n.setGroup("fixture").setGroupSummary(true);
        if (mode.equals("ongoing")) n.setOngoing(true);
        if (mode.equals("local")) n.setLocalOnly(true);
        if (mode.equals("plain")) n.setContentTitle("Test").setContentText(text);
        else {
            Person me = new Person.Builder().setName("Me").build();
            Person author = new Person.Builder().setName("Casey").build();
            long sent = System.currentTimeMillis() - (mode.equals("old") ? 86400000L :
                mode.equals("history") ? 600000L : 0L);
            Notification.MessagingStyle style = new Notification.MessagingStyle(me).setConversationTitle("Fixture room")
                .setGroupConversation(true);
            if (mode.equals("history")) {
                style.addHistoricMessage(new Notification.MessagingStyle.Message("Archived", sent - 990000, author))
                    .addMessage("Too old", sent - 86_400_000L, author)
                    .addMessage("Historical message", sent - 640000, author)
                    .addMessage("Private password", sent - 630000, author)
                    .addMessage("My message", sent - 620000, (Person)null)
                    .addMessage("Hidden message", sent - 610000, author);
            } else if (id == 17) style.addMessage("Historical message", sent - 640000, author);
            style.addMessage(text, sent, mode.equals("self") ? (Person)null : author);
            n.setStyle(style);
        }
        Notification result = n.build();
        if (mode.equals("masked")) result.extras.putCharSequence(Notification.EXTRA_TEXT, "You have a new message.");
        try {
            nm.notify(id, result);
        } catch (IllegalArgumentException unsupported) {
            // API 35 rejects immutable RemoteInput actions at post time.
            if (!mode.equals("readonly")) throw unsupported;
            result.actions = null;
            nm.notify(id, result);
        }
        if (mode.equals("duplicate")) nm.notify(id, result);
        finish();
    }

    private PendingIntent reply(String channel, boolean immutable) {
        return PendingIntent.getBroadcast(this, 0, new Intent(this, Reply.class).setAction(channel),
            immutable ? PendingIntent.FLAG_IMMUTABLE : PendingIntent.FLAG_MUTABLE);
    }
}
