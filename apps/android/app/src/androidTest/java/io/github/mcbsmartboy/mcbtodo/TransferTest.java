package io.github.mcbsmartboy.mcbtodo;

import static org.junit.Assert.assertEquals;
import static org.junit.Assert.assertFalse;
import static org.junit.Assert.assertTrue;
import static org.junit.Assert.fail;

import android.content.Context;
import android.content.SharedPreferences;

import androidx.test.ext.junit.runners.AndroidJUnit4;
import androidx.test.platform.app.InstrumentationRegistry;

import org.json.JSONObject;
import org.junit.Test;
import org.junit.runner.RunWith;

import java.io.File;
import java.io.IOException;
import java.nio.charset.StandardCharsets;
import java.nio.file.Files;

/** Run through the packaged JNI bridge without touching the Activity's own board. */
@RunWith(AndroidJUnit4.class)
public final class TransferTest {
    private JSONObject command(String root, String name) throws Exception {
        JSONObject request = new JSONObject().put("op", name);
        if (name.equals("restore") || name.equals("export") || name.equals("previous")) {
            request.put("cursor", command(root, "list").getString("cursor"));
        }
        return ok(root, request.toString());
    }

    private JSONObject ok(String root, String request) throws Exception {
        JSONObject reply = new JSONObject(NativeBridge.dispatch(root, request));
        assertTrue(reply.toString(), reply.getBoolean("ok"));
        return reply;
    }

    private void activate(String root, JSONObject preview) throws Exception {
        JSONObject request = new JSONObject().put("op", "activate").put("token", preview.getString("token"));
        ok(root, request.toString());
        ok(root, request.toString());
    }

    @Test public void damagedPreferencesMustNotLookLikeFirstLaunch() throws Exception {
        Context context = InstrumentationRegistry.getInstrumentation().getTargetContext();
        File data = Files.createTempDirectory(context.getCacheDir().toPath(), "prefs").toFile();
        File dir = new File(data, "shared_prefs");
        assertTrue(dir.mkdir());
        File xml = new File(dir, "decisions.xml");
        SharedPreferences empty = context.getSharedPreferences(data.getName(), Context.MODE_PRIVATE);
        Decisions.verify(data, empty);
        Files.write(xml.toPath(), "<map/>\n".getBytes(StandardCharsets.UTF_8));
        Decisions.verify(data, empty);
        for (String damaged : new String[]{"", "<map>", "<map><string name=\"pending\">原请求</string></map>",
                "<map/>broken", "<map/><map/>"}) {
            Files.write(xml.toPath(), damaged.getBytes(StandardCharsets.UTF_8));
            try {
                Decisions.verify(data, empty);
                fail("unexpectedly accepted a damaged or mismatched journal");
            } catch (IOException expected) {
                assertTrue(xml.isFile());
            }
        }
        assertTrue(xml.renameTo(new File(dir, "decisions.xml.bak")));
        try {
            Decisions.verify(data, empty);
            fail("unresolved preference backup was ignored");
        } catch (IOException expected) {
            assertFalse(xml.exists());
        }
    }

    @Test public void staleReviewAndDamagedRequestRemainRecoverable() throws Exception {
        Context context = InstrumentationRegistry.getInstrumentation().getTargetContext();
        File dir = Files.createTempDirectory(context.getCacheDir().toPath(), "review").toFile();
        File root = new File(dir, "workspace");
        String path = root.getPath();
        SharedPreferences journal = context.getSharedPreferences(dir.getName(), Context.MODE_PRIVATE);
        String cursor = command(path, "list").getString("cursor");
        String pending = Workspace.change("add", cursor, null, "唯一一次");
        assertTrue(journal.edit().putString("pending", pending).commit());
        assertFalse(Decisions.lookup(root, journal, pending));
        assertEquals(cursor, command(path, "list").getString("cursor"));
        String current = ok(path, pending).getString("cursor");
        try {
            Decisions.archive(root, journal, pending, false);
            fail("stale review archived a newly committed request");
        } catch (IOException expected) {
            assertEquals(pending, journal.getString("pending", null));
        }
        assertTrue(Decisions.lookup(root, journal, pending));
        String mismatch = new JSONObject(pending).put("title", "另一个请求").toString();
        assertTrue(journal.edit().putString("pending", mismatch).commit());
        for (String change : new String[]{pending, mismatch}) {
            try {
                Decisions.archive(root, journal, change, true);
                fail("stale journal or mismatched intent was acknowledged");
            } catch (IOException expected) {
                assertEquals(mismatch, journal.getString("pending", null));
            }
        }
        String damaged = "{原文未写完\n🔎";
        assertTrue(journal.edit().putString("pending", damaged).putString("retired", pending).commit());
        JSONObject handoff = Decisions.exportPreview(journal);
        assertEquals(damaged, handoff.getString("pending"));
        assertEquals(pending, handoff.getString("retired"));
        assertTrue(handoff.has("acknowledged") && handoff.isNull("acknowledged"));
        assertEquals(1, ok(path, handoff.toString()).getInt("count"));
        assertTrue(new File(dir, "workspace.out.tar").length() > 0);
        assertEquals(damaged, journal.getString("pending", null));
        assertEquals(current, command(path, "list").getString("cursor"));
    }

    @Test public void restoreRequiresExplicitChoiceAndRetainsOriginal() throws Exception {
        File cache = InstrumentationRegistry.getInstrumentation().getTargetContext().getCacheDir();
        File dir = Files.createTempDirectory(cache.toPath(), "transfer").toFile();
        String a = new File(dir, "a").getAbsolutePath();
        String b = new File(dir, "b").getAbsolutePath();
        String cursor = command(a, "list").getString("cursor");
        String change = Workspace.change("add", cursor, null, "从另一份备份恢复");
        String id = ok(a, change).getJSONArray("items").getJSONObject(0).getString("id");
        JSONObject export = command(a, "export");
        File input = new File(b + ".in.tar");
        Files.copy(new File(a + ".out.tar").toPath(), input.toPath());
        String before = command(b, "list").getString("cursor");
        JSONObject preview = command(b, "restore");
        assertEquals(export.getString("sha256"), preview.getString("sha256"));
        assertTrue(input.delete());
        assertEquals(before, command(b, "list").getString("cursor"));
        JSONObject continued = command(b, "resume");
        assertEquals(preview.getString("token"), continued.getString("token"));
        activate(b, continued);
        assertEquals(id, command(b, "list").getJSONArray("items").getJSONObject(0).getString("id"));
        assertFalse(new JSONObject(NativeBridge.dispatch(b, change)).getBoolean("ok"));
        activate(b, command(b, "previous"));
        assertEquals(before, command(b, "list").getString("cursor"));
    }
}
