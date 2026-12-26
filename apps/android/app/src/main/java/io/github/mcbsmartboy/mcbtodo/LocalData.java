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
import java.util.ArrayList;
import java.util.List;
import java.util.Locale;
import java.util.Objects;

/** Explicit, one-document transfers. The provider never sees an internal path. */
final class LocalData {
    private static final int EXPORT = 4101;
    private static final int IMPORT = 4102;
    private static final int EXPORT_PREVIEW = 4103;
    private static final String PICKER = "picker_observation";
    private static final String PICKER_REQUEST = "picker_request";
    private static final long LIMIT = 256L * 1024 * 1024;
    private final MainActivity activity;
    private final File root;
    private final SharedPreferences journal;
    private String observation;
    private int picker;

    LocalData(MainActivity activity, Bundle saved) {
        this.activity = activity;
        root = new File(activity.getFilesDir(), "workspace");
        journal = activity.getSharedPreferences("decisions", Context.MODE_PRIVATE);
        if (saved != null) {
            observation = saved.getString(PICKER);
            picker = saved.getInt(PICKER_REQUEST);
        }
    }

    void save(Bundle saved) {
        saved.putString(PICKER, observation);
        saved.putInt(PICKER_REQUEST, picker);
    }

    private boolean isPreview() {
        return activity.getPackageName().equals("io.github.mcbsmartboy.mcbtodo.preview");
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
        List<Integer> actions = new ArrayList<>();
        if (isPreview()) actions.add(R.string.handoff_choice);
        if (state.upgrade) {
            actions.add(R.string.upgrade_choice);
            actions.add(R.string.resume_choice);
        } else if (state.pending != null) {
            actions.add(R.string.check_result);
        } else if (state.writable()) {
            actions.add(R.string.backup_choice);
            actions.add(R.string.restore_choice);
            actions.add(R.string.resume_choice);
            actions.add(R.string.previous_choice);
            actions.add(R.string.local);
        }
        if (state.archived != null) actions.add(R.string.pending_archive);
        if (actions.isEmpty()) {
            message(activity.getString(R.string.read_error));
            return;
        }
        String[] choices = new String[actions.size()];
        for (int i = 0; i < choices.length; i++) choices[i] = activity.getString(actions.get(i));
        dialog().setItems(choices, (d, i) -> {
            int action = actions.get(i);
            if (action == R.string.handoff_choice) {
                dialog().setMessage(R.string.handoff_warning)
                        .setPositiveButton(R.string.choose_file,
                                (confirm, which) -> choose(EXPORT_PREVIEW, null)).show();
            } else if (action == R.string.upgrade_choice) {
                dialog().setMessage(R.string.location).setPositiveButton(R.string.upgrade_choice,
                        (confirm, which) -> run("upgrade", null, null, null)).show();
            } else if (action == R.string.check_result) {
                review();
            } else if (action == R.string.backup_choice) {
                dialog().setMessage(R.string.backup_warning)
                        .setPositiveButton(R.string.choose_file,
                                (confirm, which) -> choose(EXPORT, state.cursor)).show();
            } else if (action == R.string.restore_choice) {
                choose(IMPORT, state.cursor);
            } else if (action == R.string.resume_choice) {
                run("resume", null, null, null);
            } else if (action == R.string.previous_choice) {
                run("previous", state.cursor, null, null);
            } else if (action == R.string.local) {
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
        String pending = activity.observed().pending;
        if (pending != null && activity.dataReady()) review(pending, null);
    }

    private void review(String pending, Boolean confirmed) {
        activity.transferring(true);
        Workspace.IO.execute(() -> {
            Boolean result;
            try {
                Decisions.verify(activity.getDataDir(), journal);
                if (confirmed == null) {
                    result = Decisions.lookup(root, journal, pending);
                } else {
                    Decisions.archive(root, journal, pending, confirmed);
                    result = confirmed;
                }
            } catch (IOException | JSONException | RuntimeException | LinkageError error) {
                result = null;
            }
            Boolean found = result;
            Workspace.MAIN.post(() -> {
                if (activity.isDestroyed() || activity.isFinishing()) return;
                activity.transferring(false);
                if (found == null) {
                    message(activity.getString(R.string.wrong_workspace) + "\n\n" + pending);
                } else if (confirmed == null) {
                    String status = activity.getString(found ? R.string.pending_found : R.string.pending_absent);
                    dialog().setMessage(activity.getString(R.string.pending_detail, status, pending))
                            .setPositiveButton(R.string.pending_close, (d, i) -> review(pending, found)).show();
                }
            });
        });
    }

    @SuppressWarnings("deprecation")
    private void choose(int request, String cursor) {
        picker = request;
        observation = cursor;
        boolean write = request != IMPORT;
        Intent intent = new Intent(write ? Intent.ACTION_CREATE_DOCUMENT : Intent.ACTION_OPEN_DOCUMENT)
                .addCategory(Intent.CATEGORY_OPENABLE).setType(write ? "application/x-tar" : "*/*");
        if (write) intent.putExtra(Intent.EXTRA_TITLE,
                request == EXPORT_PREVIEW ? "mcbtodo-preview.tar" : "mcbtodo-android.tar");
        try {
            activity.startActivityForResult(intent, request);
        } catch (ActivityNotFoundException e) {
            picker = 0;
            observation = null;
            message(activity.getString(R.string.provider_missing));
        }
    }

    void onResult(int request, int result, Intent data) {
        if (request != EXPORT && request != IMPORT && request != EXPORT_PREVIEW) return;
        if (request != picker) return;
        picker = 0;
        String cursor = observation;
        observation = null;
        if (result != Activity.RESULT_OK) return;
        if (data == null || data.getData() == null
                || !ContentResolver.SCHEME_CONTENT.equals(data.getData().getScheme())
                || (request == EXPORT_PREVIEW ? !isPreview() : cursor == null)) {
            message(activity.getString(R.string.transfer_failed));
            return;
        }
        // Android can return a document to a fresh Activity while the initial
        // list is still queued. The selected cursor is checked in Rust.
        run(request == IMPORT ? "restore" : request == EXPORT_PREVIEW ? "export_preview" : "export",
                cursor, null, data.getData());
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
        Decisions.verify(activity.getDataDir(), journal);
        JSONObject command;
        if (op.equals("export_preview")) {
            if (!isPreview()) throw new IOException();
            // The picker can return to a recreated Activity before it has
            // loaded the board. Always take the latest complete journal.
            command = Decisions.exportPreview(journal);
        } else {
            if (!Objects.equals(pending, journal.getString("pending", null))) throw new IOException();
            if (pending != null && !op.equals("upgrade") && !op.equals("resume") && !op.equals("activate")) {
                throw new IOException();
            }
            command = new JSONObject().put("op", op).put("cursor", cursor).put("token", token);
        }
        ContentResolver provider = activity.getContentResolver();
        boolean exporting = op.equals("export") || op.equals("export_preview");
        File temp = new File(root.getParentFile(), exporting ? "workspace.out.tar" : "workspace.in.tar");
        try {
            if (op.equals("restore")) {
                try (InputStream in = provider.openInputStream(uri); FileOutputStream out = new FileOutputStream(temp)) {
                    copy(in, out);
                    out.getFD().sync();
                }
            }
            JSONObject reply = new JSONObject(NativeBridge.dispatch(root.getPath(), command.toString()));
            if (!reply.getBoolean("ok")) throw new IOException();
            if (exporting) {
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
                    } else if (op.equals("export") || op.equals("export_preview")) {
                        message(activity.getString(R.string.exported, response.getInt("count"),
                                response.getString("sha256")));
                    } else if (op.equals("activate")) {
                        Toast.makeText(activity, R.string.activated, Toast.LENGTH_SHORT).show();
                    } else {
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
