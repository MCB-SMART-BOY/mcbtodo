package io.github.mcbsmartboy.mcbtodo;

import android.content.SharedPreferences;

import org.json.JSONException;
import org.json.JSONObject;
import org.xmlpull.v1.XmlPullParser;
import org.xmlpull.v1.XmlPullParserException;

import java.io.File;
import java.io.FileInputStream;
import java.io.IOException;
import java.nio.file.Files;
import java.nio.file.LinkOption;
import java.util.Map;

/** Called on Workspace.IO, in the same queue as board changes and transfers. */
final class Decisions {
    private Decisions() {}

    static void verify(File dataDir, SharedPreferences journal) throws IOException {
        // Read through Android first so it has a chance to recover its .bak.
        // Android can also return an empty map if XML decoding failed.
        Map<String, ?> entries = journal.getAll();
        File directory = new File(dataDir, "shared_prefs");
        File xml = new File(directory, "decisions.xml");
        File backup = new File(directory, "decisions.xml.bak");
        if (!Files.notExists(backup.toPath(), LinkOption.NOFOLLOW_LINKS)) throw new IOException();
        if (!entries.isEmpty() || Files.notExists(xml.toPath(), LinkOption.NOFOLLOW_LINKS)) return;
        if (!Files.isRegularFile(xml.toPath(), LinkOption.NOFOLLOW_LINKS)) throw new IOException();
        try (FileInputStream in = new FileInputStream(xml)) {
            XmlPullParser parser = android.util.Xml.newPullParser();
            parser.setInput(in, "UTF-8");
            if (parser.nextTag() != XmlPullParser.START_TAG || !"map".equals(parser.getName())
                    || parser.nextTag() != XmlPullParser.END_TAG || !"map".equals(parser.getName())) {
                throw new IOException();
            }
            while (parser.next() != XmlPullParser.END_DOCUMENT) {
                if (!parser.isWhitespace()) throw new IOException();
            }
        } catch (XmlPullParserException invalid) {
            throw new IOException(invalid);
        }
    }

    static JSONObject exportPreview(SharedPreferences journal) throws JSONException, IOException {
        Map<String, ?> entries = journal.getAll();
        JSONObject command = new JSONObject().put("op", "export_preview");
        for (String key : new String[]{"pending", "retired", "acknowledged"}) {
            Object value = entries.get(key);
            if (value != null && !(value instanceof String)) throw new IOException();
            // A malformed request is still evidence. Never parse or re-encode
            // its contents when exporting the journal.
            command.put(key, value == null ? JSONObject.NULL : value);
        }
        return command;
    }

    static boolean lookup(File root, SharedPreferences journal, String pending)
            throws IOException, JSONException {
        if (pending == null || !pending.equals(journal.getString("pending", null))) throw new IOException();
        JSONObject check = new JSONObject().put("op", "pending").put("change", pending);
        JSONObject reply = new JSONObject(NativeBridge.dispatch(root.getPath(), check.toString()));
        if (!reply.getBoolean("ok") || !Workspace.requestId(pending).equals(reply.getString("request_id"))) {
            throw new IOException();
        }
        return reply.getBoolean("receipt");
    }

    static void archive(File root, SharedPreferences journal, String pending, boolean observed)
            throws IOException, JSONException {
        // Reject a stale confirmation, including a receipt found since the
        // dialog was shown. A negative lookup is never an acknowledgement.
        if (lookup(root, journal, pending) != observed) throw new IOException();
        String prior = journal.getString("retired", null);
        String acknowledged = journal.getString("acknowledged", null);
        String history = prior == null ? pending : prior + "\n\n" + pending;
        SharedPreferences.Editor edit = journal.edit().putString("retired", history).remove("pending");
        if (observed) edit.putString("acknowledged", Workspace.requestId(pending));
        if (!edit.commit()) {
            // SharedPreferences also changes its in-memory map on failed disk
            // writes. Keep this process from acting on a failed confirmation.
            journal.edit().putString("pending", pending).putString("retired", prior)
                    .putString("acknowledged", acknowledged).commit();
            throw new IOException();
        }
    }
}
