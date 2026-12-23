package test.szchat.synthetic;

import android.app.RemoteInput;
import android.content.BroadcastReceiver;
import android.content.Context;
import android.content.Intent;
import android.content.SharedPreferences;
import android.os.Bundle;

/** Record only synthetic verdicts. No reply body is stored. */
public final class Reply extends BroadcastReceiver {
    @Override public void onReceive(Context context, Intent intent) {
        Bundle result = RemoteInput.getResultsFromIntent(intent);
        String label = intent.getAction();
        boolean ok = result != null && ("For " + label).equals(result.getCharSequence("message"))
                && RemoteInput.getResultsSource(intent) == RemoteInput.SOURCE_FREE_FORM_INPUT;
        SharedPreferences prefs = context.getSharedPreferences("test", Context.MODE_PRIVATE);
        prefs.edit().putString("received", prefs.getString("received", "") + (ok ? label : "!")).apply();
    }
}
