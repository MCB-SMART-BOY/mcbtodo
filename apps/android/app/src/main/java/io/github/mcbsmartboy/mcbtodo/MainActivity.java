package io.github.mcbsmartboy.mcbtodo;

import android.app.Activity;
import android.graphics.Canvas;
import android.graphics.ColorFilter;
import android.graphics.Insets;
import android.graphics.Paint;
import android.graphics.PixelFormat;
import android.graphics.drawable.Drawable;
import android.os.Build;
import android.os.Bundle;
import android.view.View;
import android.view.WindowInsets;
import android.view.inputmethod.EditorInfo;
import android.view.inputmethod.InputMethodManager;
import android.widget.Button;
import android.widget.EditText;
import android.widget.ListView;
import android.widget.RadioGroup;
import android.widget.TextView;
import android.widget.Toast;

import java.time.LocalDate;
import java.time.format.DateTimeFormatter;
import java.util.Locale;

public final class MainActivity extends Activity {
    private PreviewExport export;
    private Workspace workspace;
    private LocalData data;
    private Workspace.State board = new Workspace.State();
    private TaskList tasks;
    private RadioGroup filters;
    private EditText title;
    private Button submit;
    private Button retry;
    private String editing;
    private String editCursor;
    private String draftId;
    private boolean busy;
    private boolean transferring;

    @Override protected void onCreate(Bundle saved) {
        super.onCreate(saved);
        // The migration package must never open, initialize or upgrade the board.
        if (PreviewExport.enabled(this)) {
            setContentView(R.layout.handoff);
            export = (PreviewExport) getLastNonConfigurationInstance();
            if (export == null) export = new PreviewExport(saved);
            fitWindow();
            export.attach(this);
            return;
        }
        setContentView(R.layout.board);
        fitWindow();
        workspace = new Workspace(this);
        data = new LocalData(this, saved);
        findViewById(R.id.data).setOnClickListener(view -> data.menu());
        title = findViewById(R.id.title);
        submit = findViewById(R.id.submit);
        retry = findViewById(R.id.retry);
        tasks = new TaskList(this);
        ListView list = findViewById(R.id.tasks);
        list.setAdapter(tasks);
        filters = findViewById(R.id.filters);
        filters.setOnCheckedChangeListener((group, id) -> {
            filter();
            list.setSelection(0);
        });
        if (saved != null) {
            editing = saved.getString("editing");
            editCursor = saved.getString("base");
            draftId = saved.getString("submitted");
            title.setText(saved.getString("draft", ""));
            setEditing();
        }
        title.setOnEditorActionListener((view, action, event) -> {
            if (action != EditorInfo.IME_ACTION_DONE) return false;
            save();
            return true;
        });
        findViewById(R.id.refresh).setOnClickListener(view -> run(null));
        findViewById(R.id.cancel).setOnClickListener(view -> reset());
        submit.setOnClickListener(view -> save());
        retry.setOnClickListener(view -> {
            if (board.upgrade) data.menu();
            else if (board.pending != null) data.review();
            else run(null);
        });
        run(null);
    }

    @Override protected void onResume() {
        super.onResume();
        if (export != null) return;
        TextView date = findViewById(R.id.date);
        date.setText(LocalDate.now().format(DateTimeFormatter.ofPattern("M月d日  EEEE", Locale.CHINA)));
    }

    @Override protected void onSaveInstanceState(Bundle saved) {
        super.onSaveInstanceState(saved);
        if (export != null) {
            export.save(saved);
            return;
        }
        data.save(saved);
        saved.putString("editing", editing);
        saved.putString("base", editCursor);
        saved.putString("submitted", draftId);
        saved.putString("draft", title.getText().toString());
    }

    @Override public Object onRetainNonConfigurationInstance() {
        return export;
    }

    @Override protected void onDestroy() {
        if (export != null) export.detach(this);
        super.onDestroy();
    }

    @SuppressWarnings("deprecation") // Native inset handling on API 30–34.
    private void fitWindow() {
        View root = findViewById(R.id.board);
        float density = getResources().getDisplayMetrics().density;
        if (Build.VERSION.SDK_INT >= 30) {
            if (Build.VERSION.SDK_INT < 35) getWindow().setDecorFitsSystemWindows(false);
            int bottom = root.getPaddingBottom();
            int side = root.getPaddingLeft();
            root.setOnApplyWindowInsetsListener((view, insets) -> {
                Insets safe = insets.getInsets(WindowInsets.Type.systemBars()
                        | WindowInsets.Type.displayCutout() | WindowInsets.Type.ime());
                int margin = Math.max(0, Math.round((view.getWidth() - 720 * density) / 2));
                view.setPadding(side + margin + safe.left, safe.top,
                        side + margin + safe.right, bottom + safe.bottom);
                return insets;
            });
        }
        if (export != null) return;
        root.addOnLayoutChangeListener((view, left, top, right, bottom, l, t, r, b) -> {
            float height = (bottom - top - view.getPaddingBottom() - view.getPaddingTop()) / density;
            visible(R.id.summary, height >= 510);
            visible(R.id.header, height >= 340);
            visible(R.id.empty_icon, height >= 410);
        });
    }

    private void visible(int id, boolean show) {
        findViewById(id).setVisibility(show ? View.VISIBLE : View.GONE);
    }

    private void setEditing() {
        visible(R.id.cancel, editing != null);
        submit.setText(editing == null ? R.string.add : R.string.save);
    }

    private void reset() {
        editing = null;
        editCursor = null;
        draftId = null;
        setEditing();
        title.setText("");
        title.clearFocus();
        getSystemService(InputMethodManager.class).hideSoftInputFromWindow(title.getWindowToken(), 0);
    }

    void edit(Workspace.Item item) {
        if (busy || !board.writable() || !board.items.contains(item)) return;
        if (editing != null || title.length() != 0) {
            Toast.makeText(this, R.string.draft, Toast.LENGTH_SHORT).show();
            return;
        }
        editing = item.id;
        editCursor = board.cursor;
        setEditing();
        title.setText(item.title);
        title.requestFocus();
        title.selectAll();
        getSystemService(InputMethodManager.class).showSoftInput(title, InputMethodManager.SHOW_IMPLICIT);
    }

    void toggle(Workspace.Item item) {
        if (busy || !board.writable() || !board.items.contains(item)) return;
        if (editing != null) {
            Toast.makeText(this, R.string.draft, Toast.LENGTH_SHORT).show();
            return;
        }
        run(Workspace.change(item.done ? "reopen" : "complete", board.cursor, item.id, null));
    }

    private void save() {
        if (busy || !board.writable()) return;
        String value = title.getText().toString().trim();
        if (value.isEmpty()) {
            title.setError(getString(R.string.invalid));
            return;
        }
        String change = Workspace.change(editing == null ? "add" : "edit", board.cursor, editing, value);
        draftId = Workspace.requestId(change);
        run(change);
    }

    private void run(String change) {
        if (busy) return;
        busy = true;
        controls();
        workspace.run(change, state -> {
            if (isFinishing() || isDestroyed()) return;
            busy = transferring;
            board = state;
            if (state.pending == null && draftId != null && draftId.equals(state.acknowledged)) {
                if (editing == null && filters.getCheckedRadioButtonId() == R.id.completed) {
                    filters.check(R.id.all);
                }
                reset();
            } else if (editing != null && state.writable() && !state.cursor.equals(editCursor)) {
                // Require a fresh, explicit save if a reload changed the edit base.
                editCursor = state.cursor;
                state.error = R.string.conflict;
            }
            controls();
            showSummary();
            filter();
        });
    }

    @SuppressWarnings("deprecation")
    @Override protected void onActivityResult(int request, int result, android.content.Intent intent) {
        super.onActivityResult(request, result, intent);
        if (export != null) export.onResult(request, result, intent);
        else data.onResult(request, result, intent);
    }

    Workspace.State observed() { return board; }

    boolean dataReady() {
        if (busy) return false;
        // Recovery must stay accessible even
        // when an unresolved operation has left a disabled draft.
        if (!board.writable()) return true;
        if (editing != null || title.length() != 0) {
            Toast.makeText(this, R.string.draft, Toast.LENGTH_SHORT).show();
            return false;
        }
        return true;
    }

    void transferring(boolean active) {
        transferring = active;
        busy = active;
        if (active) controls();
        else run(null);
    }

    private void controls() {
        boolean live = !busy && board.writable();
        visible(R.id.busy, busy);
        findViewById(R.id.data).setEnabled(!busy);
        title.setEnabled(live);
        submit.setEnabled(live);
        submit.setAlpha(live ? 1f : 0.45f);
        findViewById(R.id.cancel).setEnabled(live);
        findViewById(R.id.refresh).setEnabled(!busy);
        visible(R.id.notice, board.error != 0);
        if (board.error != 0) {
            TextView message = findViewById(R.id.message);
            message.setText(board.error);
            visible(R.id.retry, !board.writable());
            retry.setEnabled(!busy);
            retry.setText(board.upgrade ? R.string.review_upgrade
                    : board.pending == null ? R.string.retry : R.string.check_result);
        }
    }

    private void filter() {
        int selection = filters.getCheckedRadioButtonId();
        tasks.show(board.items, selection);
        visible(R.id.empty, board.cursor != null && tasks.isEmpty());
        if (tasks.isEmpty()) {
            TextView empty = findViewById(R.id.empty_title);
            empty.setText(board.items.isEmpty() ? R.string.empty
                    : selection == R.id.open ? R.string.empty_open : R.string.empty_done);
            visible(R.id.empty_hint, board.items.isEmpty());
        }
    }

    private void showSummary() {
        int done = 0;
        for (Workspace.Item item : board.items) if (item.done) done++;
        int count = board.items.size();
        TextView summary = findViewById(R.id.progress);
        TextView ring = findViewById(R.id.ring);
        visible(R.id.ring, board.cursor != null);
        if (board.cursor == null) {
            summary.setText(R.string.local);
            return;
        }
        summary.setText(count == 0 ? getString(R.string.progress_empty)
                : getString(R.string.progress, done, count));
        float ratio = count == 0 ? 0 : (float) done / count;
        ring.setText(getString(R.string.progress_percent, Math.round(ratio * 100)));
        ring.setBackground(new Ring(ratio, getColor(R.color.mint)));
    }

    private static final class Ring extends Drawable {
        private final Paint paint = new Paint(Paint.ANTI_ALIAS_FLAG);
        private final float ratio;
        private final int color;

        Ring(float ratio, int color) {
            this.ratio = ratio;
            this.color = color;
            paint.setStyle(Paint.Style.STROKE);
            paint.setStrokeCap(Paint.Cap.ROUND);
        }

        @Override public void draw(Canvas canvas) {
            int size = getBounds().width();
            float pad = size / 20f;
            paint.setStrokeWidth(2 * pad);
            paint.setColor(0xff385b68);
            canvas.drawCircle(size / 2f, size / 2f, size / 2f - pad, paint);
            paint.setColor(color);
            canvas.drawArc(pad, pad, size - pad, size - pad, -90, ratio * 360, false, paint);
        }

        @Override public void setAlpha(int alpha) { paint.setAlpha(alpha); }
        @Override public void setColorFilter(ColorFilter filter) { paint.setColorFilter(filter); }
        @SuppressWarnings("deprecation")
        @Override public int getOpacity() { return PixelFormat.TRANSLUCENT; }
    }
}
