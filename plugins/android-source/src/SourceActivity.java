package app.shenzhen.source;

import android.Manifest;
import android.app.Activity;
import android.app.AlertDialog;
import android.content.Intent;
import android.content.pm.ResolveInfo;
import android.graphics.Color;
import android.graphics.Typeface;
import android.os.Build;
import android.os.Bundle;
import android.provider.Settings;
import android.text.InputType;
import android.view.View;
import android.view.WindowManager;
import android.view.inputmethod.EditorInfo;
import android.widget.*;
import java.util.TreeSet;

public final class SourceActivity extends Activity {
    private TextView state, details;
    private Button select, start, access, alerts;
    private EditText key;
    private CheckBox replies, recent;
    private String selected;
    private static final int BLUE = 0xff136da7;

    @Override public void onCreate(Bundle saved) {
        super.onCreate(saved);
        getWindow().addFlags(WindowManager.LayoutParams.FLAG_SECURE);
        ScrollView scroll = new ScrollView(this);
        LinearLayout body = new LinearLayout(this);
        body.setOrientation(LinearLayout.VERTICAL);
        int margin = (int)(getResources().getDisplayMetrics().density * 20);
        scroll.setOnApplyWindowInsetsListener((v, insets) -> {
            android.graphics.Insets bars = insets.getInsets(android.view.WindowInsets.Type.systemBars());
            body.setPadding(margin + bars.left, margin + bars.top, margin + bars.right, margin + bars.bottom);
            return insets;
        });
        scroll.addView(body);
        label(body, "SZ Chat source", 25, true);
        state = label(body, "", 17, true);
        state.setTextColor(BLUE);
        label(body, "Send new message previews from one app to the paired bridge on this computer. Only while the emulator is unlocked.", 15, false);
        select = button(body, "Choose app", this::choose);
        details = label(body, "No app selected", 14, false);
        key = new EditText(this);
        key.setHint("Bridge key");
        key.setSingleLine(true);
        key.setInputType(InputType.TYPE_CLASS_TEXT | InputType.TYPE_TEXT_VARIATION_PASSWORD);
        key.setImeOptions(EditorInfo.IME_ACTION_DONE | EditorInfo.IME_FLAG_NO_EXTRACT_UI | EditorInfo.IME_FLAG_NO_PERSONALIZED_LEARNING);
        key.setSaveEnabled(false);
        key.setImportantForAutofill(View.IMPORTANT_FOR_AUTOFILL_NO);
        key.setImportantForContentCapture(View.IMPORTANT_FOR_CONTENT_CAPTURE_NO);
        body.addView(key);
        label(body, "Android grants access to all notifications. Only the chosen package can send previews. Sensitive text filters can miss secrets.", 14, false);
        access = button(body, "Notification access", () -> {
            Intent page = new Intent(Settings.ACTION_NOTIFICATION_LISTENER_DETAIL_SETTINGS)
                .putExtra(Settings.EXTRA_NOTIFICATION_LISTENER_COMPONENT_NAME, Bridge.listener(this).flattenToString());
            try { startActivity(page); }
            catch (android.content.ActivityNotFoundException e) { startActivity(new Intent(Settings.ACTION_NOTIFICATION_LISTENER_SETTINGS)); }
        });
        alerts = button(body, "Allow status notification", () -> {
            if (Build.VERSION.SDK_INT >= 33 && checkSelfPermission(Manifest.permission.POST_NOTIFICATIONS) !=
                    android.content.pm.PackageManager.PERMISSION_GRANTED) {
                requestPermissions(new String[]{Manifest.permission.POST_NOTIFICATIONS}, 1);
            } else {
                startActivity(new Intent(Settings.ACTION_APP_NOTIFICATION_SETTINGS).putExtra(Settings.EXTRA_APP_PACKAGE, getPackageName()));
            }
        });
        recent = option(body, "Include recent messages in active notifications");
        replies = option(body, "Allow the bridge to send replies");
        label(body, "Recent messages cover up to 24 hours. Replies use the app’s Reply button on active notifications only.", 14, false);
        start = button(body, "Start forwarding", this::toggle);
        start.setFilterTouchesWhenObscured(true);
        start.setTextColor(Color.WHITE);
        label(body, "Stop clears the key. Forwarding ends when the process stops.", 14, false);
        setContentView(scroll);
    }

    private TextView label(LinearLayout body, String text, int size, boolean bold) {
        TextView v = new TextView(this);
        v.setText(text);
        v.setTextSize(size);
        v.setTextColor(0xff263744);
        v.setPadding(8, 12, 8, 18);
        if (bold) v.setTypeface(Typeface.DEFAULT_BOLD);
        body.addView(v);
        return v;
    }

    private CheckBox option(LinearLayout body, String title) {
        CheckBox box = new CheckBox(this);
        box.setText(title);
        box.setSaveEnabled(false);
        box.setFilterTouchesWhenObscured(true);
        body.addView(box);
        return box;
    }

    private Button button(LinearLayout body, String title, Runnable action) {
        Button b = new Button(this);
        b.setText(title);
        b.setAllCaps(false);
        b.setTextColor(BLUE);
        b.setOnClickListener(v -> action.run());
        body.addView(b);
        return b;
    }

    private void choose() {
        TreeSet<String> packages = new TreeSet<>();
        Intent launcher = new Intent(Intent.ACTION_MAIN).addCategory(Intent.CATEGORY_LAUNCHER);
        for (ResolveInfo ri : getPackageManager().queryIntentActivities(launcher, 0)) {
            android.content.pm.ApplicationInfo app = ri.activityInfo.applicationInfo;
            if (Bridge.eligible(this, app)) packages.add(app.packageName);
        }
        String[] ids = packages.toArray(new String[0]);
        new AlertDialog.Builder(this).setTitle("Choose one package")
            .setItems(ids, (dialog, index) -> {
                selected = ids[index];
                recent.setChecked(false);
                replies.setChecked(false);
                key.setText("");
                refresh();
            }).setNegativeButton("Cancel", null).show();
    }

    private void toggle() {
        if (Bridge.current() != null) {
            Bridge.stop(this, "Off");
        } else if (selected == null) {
            choose();
        } else if (!Bridge.access(this) || !Bridge.visible(this)) {
            state.setText("Allow notification access and status first");
        } else {
            try { Bridge.start(this, selected, key.getText().toString().trim(), recent.isChecked(), replies.isChecked()); }
            catch (IllegalArgumentException e) { state.setText("Check the 43-character bridge key"); }
            catch (Exception e) { state.setText("Check app and permissions"); }
            finally { key.setText(""); }
        }
    }

    private void refresh() {
        Bridge bridge = Bridge.current();
        if (bridge != null && (!Bridge.access(this) || !Bridge.visible(this))) {
            Bridge.stop(this, "Off · Permissions changed");
            return;
        }
        boolean on = bridge != null;
        if (on) selected = bridge.source;
        if (on || !replies.isEnabled()) {
            replies.setChecked(on && bridge.replies != null);
            recent.setChecked(on && bridge.includeRecent);
        }
        replies.setEnabled(!on);
        recent.setEnabled(!on);
        state.setText(Bridge.status);
        details.setText(selected == null ? "No app selected" : selected);
        select.setEnabled(!on);
        key.setVisibility(on ? View.GONE : View.VISIBLE);
        access.setText(Bridge.access(this) ? "Manage notification access" : "Allow notification access");
        alerts.setVisibility(Bridge.visible(this) ? View.GONE : View.VISIBLE);
        start.setText(on ? "Stop forwarding" : "Start forwarding");
        start.setBackgroundTintList(android.content.res.ColorStateList.valueOf(on ? 0xffa13c37 : BLUE));
    }

    @Override protected void onResume() {
        super.onResume();
        Bridge.changed = this::refresh;
        refresh();
    }

    @Override protected void onPause() {
        Bridge.changed = null;
        key.setText("");
        super.onPause();
    }
}
