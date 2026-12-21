package io.github.mcbsmartboy.mcbtodo;

import static org.junit.Assert.assertEquals;
import static org.junit.Assert.assertTrue;
import static org.junit.Assert.fail;

import android.app.Instrumentation;
import android.content.Context;
import android.content.Intent;
import android.os.SystemClock;
import android.view.View;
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
        assertTrue(context.getSharedPreferences("decisions", Context.MODE_PRIVATE).edit()
                .putString("pending", change).commit());
        assertTrue(new JSONObject(NativeBridge.dispatch(root.getPath(), change)).getBoolean("ok"));
        start();
        await("request confirmation", () -> activity.findViewById(R.id.retry).isShown()
                && !activity.findViewById(R.id.submit).isEnabled());
        click(R.id.retry);
        await("known receipt", () -> activity.findViewById(R.id.submit).isEnabled()
                && !activity.findViewById(R.id.notice).isShown());
        JSONObject after = new JSONObject(NativeBridge.dispatch(root.getPath(), "{\"op\":\"list\"}"));
        assertEquals(2, after.getJSONArray("items").length());
    }
}
