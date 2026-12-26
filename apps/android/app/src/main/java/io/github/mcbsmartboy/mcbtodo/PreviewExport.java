package io.github.mcbsmartboy.mcbtodo;

import android.app.Activity;
import android.content.ContentResolver;
import android.content.Context;
import android.content.Intent;
import android.content.SharedPreferences;
import android.net.Uri;
import android.os.Bundle;
import android.view.View;
import android.widget.Button;
import android.widget.TextView;

import org.json.JSONException;
import org.json.JSONObject;

import java.io.File;
import java.io.IOException;
import java.security.NoSuchAlgorithmException;

/** Export-only launcher for the independently signed preview. No board operations. */
final class PreviewExport {
    private static final int REQUEST = 4103;
    private static final String PICKING = "handoff.picking";
    private static final String WRITING = "handoff.writing";
    private static final String STATUS = "handoff.status";
    private static final String RECEIPT = "handoff.receipt";

    private Activity activity;
    private boolean picking;
    private boolean writing;
    private int status;
    private String receipt;

    static boolean enabled(Context context) {
        return "io.github.mcbsmartboy.mcbtodo.preview".equals(context.getPackageName());
    }

    PreviewExport(Bundle saved) {
        if (saved != null) {
            picking = saved.getBoolean(PICKING);
            // A process restart cannot establish that the provider finished writing.
            status = saved.getBoolean(WRITING) ? R.string.handoff_failed : saved.getInt(STATUS);
            receipt = saved.getString(RECEIPT);
        }
    }

    void save(Bundle state) {
        state.putBoolean(PICKING, picking);
        state.putBoolean(WRITING, writing);
        state.putInt(STATUS, status);
        state.putString(RECEIPT, receipt);
    }

    void attach(Activity owner) {
        activity = owner;
        owner.findViewById(R.id.handoff_export).setOnClickListener(view -> choose());
        show();
    }

    void detach(Activity owner) {
        if (activity == owner) activity = null;
    }

    private void show() {
        if (activity == null || activity.isDestroyed() || activity.isFinishing()) return;
        TextView result = activity.findViewById(R.id.handoff_status);
        result.setVisibility(status == 0 && receipt == null ? View.GONE : View.VISIBLE);
        result.setText(receipt != null ? receipt : status == 0 ? "" : activity.getString(status));
        Button button = activity.findViewById(R.id.handoff_export);
        button.setEnabled(!picking && !writing);
        button.setText(writing ? R.string.handoff_writing
                : receipt != null ? R.string.handoff_again
                : status != 0 ? R.string.handoff_retry : R.string.handoff_choice);
    }

    private void choose() {
        if (picking || writing) return;
        picking = true;
        receipt = null;
        status = 0;
        show();
        Intent intent = new Intent(Intent.ACTION_CREATE_DOCUMENT)
                .addCategory(Intent.CATEGORY_OPENABLE)
                .setType("application/x-tar")
                .putExtra(Intent.EXTRA_TITLE, "mcbtodo-preview.tar");
        try {
            activity.startActivityForResult(intent, REQUEST);
        } catch (android.content.ActivityNotFoundException | SecurityException error) {
            picking = false;
            status = R.string.provider_missing;
            show();
        }
    }

    void onResult(int request, int result, Intent intent) {
        if (request != REQUEST || !picking) return;
        picking = false;
        Uri uri = intent == null ? null : intent.getData();
        if (result != Activity.RESULT_OK || uri == null
                || !ContentResolver.SCHEME_CONTENT.equals(uri.getScheme())) {
            status = result == Activity.RESULT_CANCELED ? R.string.handoff_cancelled : R.string.handoff_failed;
            show();
            return;
        }
        writing = true;
        show();
        Context app = activity.getApplicationContext();
        Workspace.IO.execute(() -> {
            String summary = null;
            try {
                SharedPreferences journal = app.getSharedPreferences("decisions", Context.MODE_PRIVATE);
                Decisions.verify(app.getDataDir(), journal);
                JSONObject reply = LocalData.transfer(app, new File(app.getFilesDir(), "workspace"),
                        Decisions.exportPreview(journal), uri);
                summary = app.getString(R.string.handoff_done, reply.getInt("count"), reply.getString("sha256"));
            } catch (IOException | JSONException | NoSuchAlgorithmException | RuntimeException | LinkageError error) {
                // An unverified output must never be offered as an importable file.
            }
            String verified = summary;
            Workspace.MAIN.post(() -> {
                writing = false;
                receipt = verified;
                status = verified == null ? R.string.handoff_failed : 0;
                show();
            });
        });
    }
}
