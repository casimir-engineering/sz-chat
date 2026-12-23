package test.szchat.synthetic;

import android.app.*;
import android.os.Bundle;

public final class Sample extends Activity {
    @Override public void onCreate(Bundle bundle) {
        super.onCreate(bundle);
        String mode = getIntent().getStringExtra("mode");
        if (mode == null) mode = "message";
        NotificationManager nm = getSystemService(NotificationManager.class);
        NotificationChannel channel = new NotificationChannel("fixtures", "Silent synthetic fixtures", NotificationManager.IMPORTANCE_LOW);
        channel.setSound(null, null);
        channel.enableVibration(false);
        nm.createNotificationChannel(channel);
        Notification.Builder n = new Notification.Builder(this, channel.getId()).setSmallIcon(android.R.drawable.ic_dialog_info)
            .setCategory(Notification.CATEGORY_MESSAGE).setVisibility(Notification.VISIBILITY_PUBLIC);
        String text = "Hello from the test room";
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
            long sent = System.currentTimeMillis() - (mode.equals("old") ? 86400000L : 0L);
            Notification.MessagingStyle style = new Notification.MessagingStyle(me).setConversationTitle("Fixture room")
                .setGroupConversation(true).addMessage("Historical message", sent - 640000, author)
                .addMessage(text, sent, mode.equals("self") ? (Person)null : author);
            n.setStyle(style);
        }
        Notification result = n.build();
        if (mode.equals("masked")) result.extras.putCharSequence(Notification.EXTRA_TEXT, "You have a new message.");
        nm.notify(17, result);
        if (mode.equals("duplicate")) nm.notify(17, result);
        finish();
    }
}
