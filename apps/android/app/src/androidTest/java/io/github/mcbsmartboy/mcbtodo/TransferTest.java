package io.github.mcbsmartboy.mcbtodo;

import static org.junit.Assert.assertEquals;
import static org.junit.Assert.assertFalse;
import static org.junit.Assert.assertTrue;

import androidx.test.ext.junit.runners.AndroidJUnit4;
import androidx.test.platform.app.InstrumentationRegistry;

import org.json.JSONObject;
import org.junit.Test;
import org.junit.runner.RunWith;

import java.io.File;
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
