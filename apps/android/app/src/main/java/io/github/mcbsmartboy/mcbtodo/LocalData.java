package io.github.mcbsmartboy.mcbtodo;

import android.app.Activity;
import android.app.AlertDialog;
import android.content.ActivityNotFoundException;
import android.content.ContentResolver;
import android.content.Context;
import android.content.Intent;
import android.content.SharedPreferences;
import android.net.Uri;
import android.os.Bundle;
import android.widget.Toast;

import org.json.JSONException;
import org.json.JSONObject;

import java.io.File;
import java.io.FileInputStream;
import java.io.FileOutputStream;
import java.io.IOException;
import java.io.InputStream;
import java.io.OutputStream;
import java.security.MessageDigest;
import java.security.NoSuchAlgorithmException;
import java.util.Locale;
import java.util.Objects;

/** Explicit, one-document transfers. The provider never sees an internal path. */
final class LocalData {
    private static final int EXPORT = 4101;
    private static final int IMPORT = 4102;
    private static final String PICKER = "picker_observation";
    private static final long LIMIT = 256L * 1024 * 1024;
    private final MainActivity activity;
    private final File root;
    private final SharedPreferences journal;
    private String observation;

    LocalData(MainActivity activity, Bundle saved) {
        this.activity = activity;
        root = new File(activity.getFilesDir(), "workspace");
        journal = activity.getSharedPreferences("decisions", Context.MODE_PRIVATE);
        if (saved != null) observation = saved.getString(PICKER);
    }

    void save(Bundle saved) {
        saved.putString(PICKER, observation);
    }

    private AlertDialog.Builder dialog() {
        return new AlertDialog.Builder(activity).setTitle(R.string.local)
                .setNegativeButton(android.R.string.cancel, null);
    }

    private void message(String text) {
        new AlertDialog.Builder(activity).setTitle(R.string.local).setMessage(text)
                .setPositiveButton(android.R.string.ok, null).show();
    }

    void menu() {
        if (!activity.dataReady()) return;
        Workspace.State state = activity.observed();
        if (state.upgrade) {
            dialog().setMessage(R.string.location)
                    .setPositiveButton(R.string.upgrade_choice,
                            (d, i) -> run("upgrade", null, null, null))
                    .setNeutralButton(R.string.resume_choice,
                            (d, i) -> run("resume", null, null, null)).show();
            return;
        }
        if (state.retired != null) {
            review();
            return;
        }
        if (!state.writable()) {
            message(activity.getString(state.pending == null ? R.string.read_error : R.string.pending_warning));
            return;
        }
        String[] choices = {
                activity.getString(R.string.backup_choice),
                activity.getString(R.string.restore_choice),
                activity.getString(R.string.resume_choice),
                activity.getString(R.string.previous_choice),
                activity.getString(R.string.local),
                activity.getString(R.string.pending_archive)
        };
        dialog().setItems(state.archived == null ? java.util.Arrays.copyOf(choices, 5) : choices,
                (d, i) -> {
                    if (i == 0) {
                        dialog().setMessage(R.string.backup_warning)
                                .setPositiveButton(R.string.choose_file,
                                        (confirm, which) -> choose(EXPORT, state.cursor)).show();
                    } else if (i == 1) {
                        choose(IMPORT, state.cursor);
                    } else if (i == 2) {
                        run("resume", null, null, null);
                    } else if (i == 3) {
                        run("previous", state.cursor, null, null);
                    } else if (i == 4) {
                        try {
                            message(activity.getString(R.string.location) + "\n\n"
                                    + identity(new JSONObject(state.cursor)));
                        } catch (JSONException e) {
                            message(activity.getString(R.string.read_error));
                        }
                    } else {
                        message(state.archived);
                    }
                }).show();
    }

    void review() {
        Workspace.State state = activity.observed();
        if (state.retired == null || state.pending == null || !activity.dataReady()) return;
        String status = activity.getString(state.retired ? R.string.pending_found : R.string.pending_absent);
        dialog().setMessage(activity.getString(R.string.pending_detail, status, state.pending))
                .setPositiveButton(R.string.pending_close,
                        (d, i) -> run("archive", state.cursor, null, null)).show();
    }

    @SuppressWarnings("deprecation")
    private void choose(int request, String cursor) {
        observation = cursor;
        Intent intent = new Intent(request == EXPORT ? Intent.ACTION_CREATE_DOCUMENT : Intent.ACTION_OPEN_DOCUMENT)
                .addCategory(Intent.CATEGORY_OPENABLE).setType(request == EXPORT ? "application/x-tar" : "*/*");
        if (request == EXPORT) intent.putExtra(Intent.EXTRA_TITLE, "mcbtodo-android.tar");
        try {
            activity.startActivityForResult(intent, request);
        } catch (ActivityNotFoundException e) {
            observation = null;
            message(activity.getString(R.string.provider_missing));
        }
    }

    void onResult(int request, int result, Intent data) {
        if (request != EXPORT && request != IMPORT) return;
        String cursor = observation;
        observation = null;
        if (result != Activity.RESULT_OK) return;
        if (data == null || data.getData() == null
                || !ContentResolver.SCHEME_CONTENT.equals(data.getData().getScheme()) || cursor == null) {
            message(activity.getString(R.string.transfer_failed));
            return;
        }
        // Android can return a document to a fresh Activity while the initial
        // list is still queued. The selected cursor is checked in Rust.
        run(request == IMPORT ? "restore" : "export", cursor, null, data.getData());
    }

    private static String copy(InputStream in, OutputStream out)
            throws IOException, NoSuchAlgorithmException {
        if (in == null) throw new IOException();
        long bytes = 0;
        MessageDigest sha = MessageDigest.getInstance("SHA-256");
        byte[] buffer = new byte[32768];
        for (int n; (n = in.read(buffer)) != -1;) {
            bytes += n;
            if (n == 0 || bytes > LIMIT) throw new IOException();
            sha.update(buffer, 0, n);
            if (out != null) out.write(buffer, 0, n);
        }
        StringBuilder hash = new StringBuilder();
        for (byte b : sha.digest()) hash.append(String.format(Locale.ROOT, "%02x", b & 255));
        return hash.toString();
    }

    private JSONObject execute(String op, String cursor, String token, Uri uri, String pending)
            throws IOException, JSONException, NoSuchAlgorithmException {
        if (!Objects.equals(pending, journal.getString("pending", null))) throw new IOException();
        if (op.equals("archive")) {
            if (pending == null) throw new IOException();
            JSONObject check = new JSONObject().put("op", "pending").put("change", pending);
            if (!new JSONObject(NativeBridge.dispatch(root.getPath(), check.toString())).getBoolean("ok")
                    || !journal.edit().putString("retired", pending).remove("pending").commit()) {
                throw new IOException();
            }
            return new JSONObject().put("ok", true);
        }
        if (pending != null && !op.equals("upgrade") && !op.equals("resume") && !op.equals("activate")) {
            throw new IOException();
        }
        JSONObject command = new JSONObject().put("op", op).put("cursor", cursor).put("token", token);
        ContentResolver provider = activity.getContentResolver();
        File temp = new File(root.getParentFile(), op.equals("export") ? "workspace.out.tar" : "workspace.in.tar");
        try {
            if (op.equals("restore")) {
                try (InputStream in = provider.openInputStream(uri); FileOutputStream out = new FileOutputStream(temp)) {
                    copy(in, out);
                    out.getFD().sync();
                }
            }
            JSONObject reply = new JSONObject(NativeBridge.dispatch(root.getPath(), command.toString()));
            if (!reply.getBoolean("ok")) throw new IOException();
            if (op.equals("export")) {
                String expected = reply.getString("sha256");
                try (FileInputStream in = new FileInputStream(temp);
                     OutputStream out = provider.openOutputStream(uri, "wt")) {
                    if (out == null || !copy(in, out).equals(expected)) throw new IOException();
                }
                try (InputStream check = provider.openInputStream(uri)) {
                    if (!copy(check, null).equals(expected)) throw new IOException();
                }
            }
            return reply;
        } finally {
            if (uri != null && temp.exists() && !temp.delete()) throw new IOException();
        }
    }

    private void run(String op, String cursor, String token, Uri uri) {
        String pending = activity.observed().pending;
        activity.transferring(true);
        Workspace.IO.execute(() -> {
            JSONObject result;
            try {
                result = execute(op, cursor, token, uri, pending);
            } catch (IOException | JSONException | NoSuchAlgorithmException | RuntimeException | LinkageError error) {
                result = null;
            }
            JSONObject response = result;
            Workspace.MAIN.post(() -> {
                if (activity.isDestroyed() || activity.isFinishing()) return;
                activity.transferring(false);
                try {
                    if (response == null) {
                        message(activity.getString(op.equals("resume") ? R.string.preview_missing
                                : op.equals("previous") ? R.string.previous_missing : R.string.transfer_failed));
                    } else if (op.equals("export")) {
                        message(activity.getString(R.string.exported, response.getInt("count"),
                                response.getString("sha256")));
                    } else if (op.equals("activate")) {
                        Toast.makeText(activity, R.string.activated, Toast.LENGTH_SHORT).show();
                    } else if (!op.equals("archive")) {
                        showPreview(response);
                    }
                } catch (JSONException e) {
                    message(activity.getString(R.string.read_error));
                }
            });
        });
    }

    private String identity(JSONObject cursor) throws JSONException {
        return activity.getString(R.string.identity, cursor.getString("root"),
                cursor.getString("epoch"), cursor.getLong("seq"));
    }

    private void showPreview(JSONObject preview) throws JSONException {
        String token = preview.getString("token");
        String body = activity.getString(R.string.review, identity(preview.getJSONObject("source")),
                identity(preview.getJSONObject("target")), preview.getInt("count"));
        if (!preview.isNull("sha256")) body += activity.getString(R.string.fingerprint, preview.getString("sha256"));
        if (activity.observed().pending != null) body += "\n\n" + activity.getString(R.string.retired);
        dialog().setTitle(R.string.checked).setMessage(body)
                .setPositiveButton(R.string.activate, (d, i) -> run("activate", null, token, null)).show();
    }
}
