package io.github.mcbsmartboy.mcbtodo;

import static org.junit.Assert.assertEquals;
import static org.junit.Assert.assertFalse;
import static org.junit.Assert.assertTrue;
import static org.junit.Assert.fail;

import android.app.Instrumentation;
import android.content.Context;
import android.content.Intent;
import android.content.SharedPreferences;
import android.os.SystemClock;
import android.view.View;
import android.view.accessibility.AccessibilityNodeInfo;
import android.widget.CheckBox;
import android.widget.EditText;
import android.widget.ListView;
import android.widget.RadioButton;
import android.widget.RadioGroup;
import android.widget.TextView;

import androidx.test.ext.junit.runners.AndroidJUnit4;
import androidx.test.platform.app.InstrumentationRegistry;

import org.json.JSONObject;
import org.junit.After;
import org.junit.Test;
import org.junit.runner.RunWith;

import java.io.File;
import java.util.concurrent.Callable;
import java.util.concurrent.FutureTask;
import java.util.concurrent.TimeUnit;

@RunWith(AndroidJUnit4.class)
public final class WorkspaceTest {
    private final Instrumentation device = InstrumentationRegistry.getInstrumentation();
    private final Context context = device.getTargetContext();
    private MainActivity activity;

    private <T> T onUi(Callable<T> callback) throws Exception {
        FutureTask<T> task = new FutureTask<>(callback);
        device.runOnMainSync(task);
        return task.get(10, TimeUnit.SECONDS);
    }

    private void await(String condition, Callable<Boolean> found) throws Exception {
        long limit = SystemClock.uptimeMillis() + 15000;
        do {
            if (onUi(found)) return;
            SystemClock.sleep(50);
        } while (SystemClock.uptimeMillis() < limit);
        String notice = onUi(() -> ((TextView) activity.findViewById(R.id.message)).getText().toString());
        fail(condition + " — " + notice);
    }

    private void start() {
        Intent intent = new Intent(context, MainActivity.class).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK);
        activity = (MainActivity) device.startActivitySync(intent);
    }

    @After public void finish() {
        if (activity == null) return;
        device.runOnMainSync(activity::finish);
        device.waitForIdleSync();
        activity = null;
    }

    private void click(int id) throws Exception {
        onUi(() -> {
            View target = activity.findViewById(id);
            assertTrue(target != null && target.isShown() && target.isEnabled());
            // RadioGroup listens for checked-state changes. A RadioButton
            // can switch the active filter without a View.OnClickListener.
            boolean handled = target.performClick();
            if (target instanceof RadioButton) {
                RadioGroup filters = activity.findViewById(R.id.filters);
                assertEquals(id, filters.getCheckedRadioButtonId());
                assertTrue(((RadioButton) target).isChecked());
            } else {
                assertTrue(handled);
            }
            return null;
        });
    }

    private void enter(String title) throws Exception {
        onUi(() -> {
            EditText input = activity.findViewById(R.id.title);
            assertTrue(input.isEnabled());
            input.setText(title);
            return null;
        });
        click(R.id.submit);
    }

    private void answerReview(int status, int button, String pending) {
        String text = context.getString(status);
        String answer = context.getString(button);
        long limit = SystemClock.uptimeMillis() + 15000;
        do {
            AccessibilityNodeInfo window = device.getUiAutomation().getRootInActiveWindow();
            if (window != null && context.getPackageName().contentEquals(window.getPackageName())
                    && !window.findAccessibilityNodeInfosByText(text).isEmpty()) {
                for (AccessibilityNodeInfo option : window.findAccessibilityNodeInfosByText(answer)) {
                    if (!option.isClickable() || !option.isEnabled()) continue;
                    assertEquals(pending, context.getSharedPreferences("decisions", Context.MODE_PRIVATE)
                            .getString("pending", null));
                    assertTrue(option.performAction(AccessibilityNodeInfo.ACTION_CLICK));
                    device.waitForIdleSync();
                    return;
                }
            }
            SystemClock.sleep(50);
        } while (SystemClock.uptimeMillis() < limit);
        fail("receipt review missing");
    }

    private void expect(String title, boolean done) throws Exception {
        await("expected task state", () -> {
            ListView list = activity.findViewById(R.id.tasks);
            if (!activity.findViewById(R.id.submit).isEnabled() || list.getChildCount() != 1
                    || list.getCount() != 1) return false;
            TextView label = list.getChildAt(0).findViewById(R.id.item_title);
            CheckBox box = list.getChildAt(0).findViewById(R.id.toggle);
            return title.contentEquals(label.getText()) && done == box.isChecked();
        });
    }

    @Test public void offlineDailyLoopAndLostReply() throws Exception {
        // Only run against a fresh installation in an isolated emulator.
        File root = new File(context.getFilesDir(), "workspace");
        JSONObject initial = new JSONObject(NativeBridge.dispatch(root.getPath(), "{\"op\":\"list\"}"));
        assertTrue(initial.getBoolean("ok"));
        assertEquals(0, initial.getJSONArray("items").length());
        start();
        await("ready for input", () -> activity.findViewById(R.id.submit).isEnabled());

        enter("核对行程");
        expect("核对行程", false);
        click(R.id.edit);

        // Another window edits the same item before the first one saves.
        JSONObject other = new JSONObject(NativeBridge.dispatch(root.getPath(), "{\"op\":\"list\"}"));
        String edit = Workspace.change("edit", other.getString("cursor"),
                other.getJSONArray("items").getJSONObject(0).getString("id"), "确认行程");
        assertTrue(new JSONObject(NativeBridge.dispatch(root.getPath(), edit)).getBoolean("ok"));
        enter("核对行程 🌱");
        expect("确认行程", false);
        assertTrue(onUi(() -> activity.findViewById(R.id.notice).isShown()
                && "核对行程 🌱".contentEquals(((EditText) activity.findViewById(R.id.title)).getText())));
        click(R.id.submit);
        expect("核对行程 🌱", false);
        click(R.id.toggle);
        expect("核对行程 🌱", true);
        click(R.id.open);
        await("empty filter", () -> activity.findViewById(R.id.empty).isShown());
        click(R.id.completed);
        expect("核对行程 🌱", true);
        finish();

        start();
        expect("核对行程 🌱", true);
        click(R.id.toggle);
        expect("核对行程 🌱", false);
        finish();

        // Simulate a crash after SQLite accepted the update and before the
        // first Activity removed its pending request from private storage.
        JSONObject current = new JSONObject(NativeBridge.dispatch(root.getPath(), "{\"op\":\"list\"}"));
        String change = Workspace.change("add", current.getString("cursor"), null, "整理车票");
        SharedPreferences journal = context.getSharedPreferences("decisions", Context.MODE_PRIVATE);
        assertTrue(journal.edit().putString("pending", change).commit());
        assertTrue(new JSONObject(NativeBridge.dispatch(root.getPath(), change)).getBoolean("ok"));
        start();
        await("request confirmation", () -> activity.findViewById(R.id.retry).isShown()
                && !activity.findViewById(R.id.submit).isEnabled());
        click(R.id.retry);
        answerReview(R.string.pending_found, R.string.pending_close, change);
        await("known receipt", () -> activity.findViewById(R.id.submit).isEnabled()
                && !activity.findViewById(R.id.notice).isShown());
        assertFalse(journal.contains("pending"));
        assertEquals(change, journal.getString("retired", null));
        assertEquals(Workspace.requestId(change), journal.getString("acknowledged", null));
        JSONObject after = new JSONObject(NativeBridge.dispatch(root.getPath(), "{\"op\":\"list\"}"));
        assertEquals(2, after.getJSONArray("items").length());
        finish();

        // A crash before submission leaves a perfectly valid request whose
        // cursor is still current. Looking it up must never create that task.
        String missing = Workspace.change("add", after.getString("cursor"), null, "不能重发");
        assertTrue(journal.edit().putString("pending", missing).commit());
        start();
        await("unsubmitted request", () -> activity.findViewById(R.id.retry).isShown());
        click(R.id.retry);
        answerReview(R.string.pending_absent, android.R.string.cancel, missing);
        assertEquals(missing, journal.getString("pending", null));
        finish();
        start();
        await("still pending", () -> activity.findViewById(R.id.retry).isShown());
        click(R.id.retry);
        answerReview(R.string.pending_absent, R.string.pending_close, missing);
        await("explicitly archived", () -> activity.findViewById(R.id.submit).isEnabled());
        assertFalse(journal.contains("pending"));
        assertEquals(change + "\n\n" + missing, journal.getString("retired", null));
        assertEquals(Workspace.requestId(change), journal.getString("acknowledged", null));
        JSONObject unchanged = new JSONObject(NativeBridge.dispatch(root.getPath(), "{\"op\":\"list\"}"));
        assertEquals(after.getString("cursor"), unchanged.getString("cursor"));
        assertEquals(2, unchanged.getJSONArray("items").length());
    }
}
