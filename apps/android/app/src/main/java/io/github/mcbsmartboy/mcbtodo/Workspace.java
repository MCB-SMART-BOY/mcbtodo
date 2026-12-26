package io.github.mcbsmartboy.mcbtodo;

import android.content.Context;
import android.content.SharedPreferences;
import android.os.Handler;
import android.os.Looper;

import org.json.JSONArray;
import org.json.JSONException;
import org.json.JSONObject;

import java.io.File;
import java.util.ArrayList;
import java.util.List;
import java.util.UUID;
import java.util.concurrent.Executor;
import java.util.concurrent.Executors;
import java.util.function.Consumer;

/** One queue for every Activity instance, including rotation during a commit. */
final class Workspace {
    static final Executor IO = Executors.newSingleThreadExecutor();
    static final Handler MAIN = new Handler(Looper.getMainLooper());
    private static final String PENDING = "pending";
    private static final String ACK = "acknowledged";
    private final Context context;

    Workspace(Context context) {
        this.context = context.getApplicationContext();
    }

    static final class Item {
        final String id;
        final String title;
        final boolean done;
        final boolean ready;

        Item(JSONObject json) throws JSONException {
            id = json.getString("id");
            title = json.getString("title");
            done = json.getBoolean("done");
            ready = json.getBoolean("ready");
        }
    }

    static final class State {
        final List<Item> items = new ArrayList<>();
        String cursor;
        String pending;
        String acknowledged;
        int error;
        boolean upgrade;
        Boolean retired;
        boolean wrongWorkspace;
        String archived;

        boolean writable() {
            return cursor != null && pending == null;
        }

        void accept(JSONObject json) throws JSONException {
            JSONArray values = json.getJSONArray("items");
            for (int index = 0; index < values.length(); index++) {
                items.add(new Item(values.getJSONObject(index)));
            }
            cursor = json.getString("cursor");
        }
    }

    static String change(String op, String cursor, String id, String title) {
        try {
            return new JSONObject()
                    .put("op", op)
                    .put("request_id", UUID.randomUUID().toString())
                    .put("cursor", cursor)
                    .put("id", id)
                    .put("title", title)
                    .toString();
        } catch (JSONException e) {
            throw new IllegalArgumentException(e);
        }
    }

    static String requestId(String change) {
        try {
            return new JSONObject(change).getString("request_id");
        } catch (JSONException e) {
            throw new IllegalArgumentException(e);
        }
    }

    private static boolean sameEpoch(String change, String cursor) throws JSONException {
        JSONObject before = new JSONObject(new JSONObject(change).getString("cursor"));
        JSONObject now = new JSONObject(cursor);
        return before.getString("root").equals(now.getString("root"))
                && before.getString("epoch").equals(now.getString("epoch"));
    }

    void run(String change, boolean replay, Consumer<State> receive) {
        IO.execute(() -> {
            State state = new State();
            try {
                execute(state, change, replay);
            } catch (JSONException | RuntimeException e) {
                state.items.clear();
                state.cursor = null;
                state.error = state.pending == null ? R.string.read_error : R.string.unknown;
            } catch (LinkageError e) {
                state.error = R.string.engine_error;
            }
            MAIN.post(() -> receive.accept(state));
        });
    }

    private void execute(State state, String change, boolean replay) throws JSONException {
        SharedPreferences journal = context.getSharedPreferences("decisions", Context.MODE_PRIVATE);
        state.pending = journal.getString(PENDING, null);
        state.archived = journal.getString("retired", null);
        state.acknowledged = journal.getString(ACK, null);
        String root = new File(context.getFilesDir(), "workspace").getAbsolutePath();

        // On restart, show the board but never silently replay a pending change.
        // A stale retry button must not submit a different request.
        if (replay && change != null && change.equals(state.pending)) {
            JSONObject current = new JSONObject(NativeBridge.dispatch(root, "{\"op\":\"list\"}"));
            if (!current.getBoolean("ok") || !sameEpoch(change, current.getString("cursor"))) {
                change = null; // Keep the journal if the selected root changed.
            }
        }
        if (change != null && (replay ? change.equals(state.pending) : state.pending == null)) {
            if (!journal.edit().putString(PENDING, change).commit()) {
                state.error = R.string.write_error;
                return;
            }
            state.pending = change;
            JSONObject reply = new JSONObject(NativeBridge.dispatch(root, change));
            boolean saved = reply.getBoolean("ok");
            String code = reply.optString("code");
            if (saved || code.equals("conflict") || code.equals("invalid")) {
                SharedPreferences.Editor edit = journal.edit().remove(PENDING);
                if (saved) edit.putString(ACK, requestId(change));
                if (!edit.commit()) {
                    state.error = R.string.unknown;
                    return;
                }
                state.pending = null;
                if (saved) {
                    state.acknowledged = requestId(change);
                    state.accept(reply);
                    return;
                }
                state.error = code.equals("conflict") ? R.string.conflict : R.string.invalid;
            }
        }
        if (state.pending != null) state.error = R.string.unknown;
        JSONObject board = new JSONObject(NativeBridge.dispatch(root, "{\"op\":\"list\"}"));
        if (board.getBoolean("ok")) {
            state.accept(board);
            if (state.pending != null) {
                if (!sameEpoch(state.pending, state.cursor)) {
                    JSONObject check = new JSONObject().put("op", "pending").put("change", state.pending);
                    JSONObject answer = new JSONObject(NativeBridge.dispatch(root, check.toString()));
                    if (answer.getBoolean("ok")) {
                        state.retired = answer.getBoolean("receipt");
                        state.error = R.string.retired;
                    } else {
                        state.wrongWorkspace = true;
                        state.error = R.string.wrong_workspace;
                    }
                }
            }
        } else if (board.optString("code").equals("upgrade")) {
            state.upgrade = true;
            state.error = R.string.upgrade;
        } else if (state.pending == null) {
            state.error = R.string.read_error;
        }
    }
}
