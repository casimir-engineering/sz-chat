package app.shenzhen.source;

import android.content.BroadcastReceiver;
import android.content.Context;
import android.content.Intent;

public final class Stop extends BroadcastReceiver {
    @Override public void onReceive(Context context, Intent intent) {
        Bridge.stop(context, "Off");
    }
}
