package io.github.mcbsmartboy.mcbtodo;

import android.graphics.Paint;
import android.view.LayoutInflater;
import android.view.View;
import android.view.ViewGroup;
import android.widget.BaseAdapter;
import android.widget.CheckBox;
import android.widget.TextView;
import android.widget.Toast;

import java.util.ArrayList;
import java.util.List;

final class TaskList extends BaseAdapter {
    private final List<Workspace.Item> items = new ArrayList<>();
    private final MainActivity activity;

    TaskList(MainActivity activity) {
        this.activity = activity;
    }

    void show(List<Workspace.Item> source, int filter) {
        items.clear();
        for (Workspace.Item item : source) {
            if (filter == R.id.all || item.done == (filter == R.id.completed)) {
                items.add(item);
            }
        }
        notifyDataSetChanged();
    }

    @Override public int getCount() { return items.size(); }
    @Override public long getItemId(int position) { return position; }
    @Override public Workspace.Item getItem(int position) { return items.get(position); }

    @Override public View getView(int position, View reuse, ViewGroup parent) {
        View row = reuse == null
                ? LayoutInflater.from(activity).inflate(R.layout.item, parent, false) : reuse;
        Workspace.Item item = getItem(position);
        TextView title = row.findViewById(R.id.item_title);
        CheckBox toggle = row.findViewById(R.id.toggle);
        View edit = row.findViewById(R.id.edit);

        title.setText(item.title);
        title.setTextColor(activity.getColor(item.done ? R.color.muted : R.color.ink));
        int plain = title.getPaintFlags() & ~Paint.STRIKE_THRU_TEXT_FLAG;
        title.setPaintFlags(item.done ? plain | Paint.STRIKE_THRU_TEXT_FLAG : plain);
        title.setOnClickListener(view -> activity.edit(item));
        edit.setContentDescription(activity.getString(R.string.edit, item.title));
        edit.setOnClickListener(view -> activity.edit(item));
        toggle.setChecked(item.done);
        boolean blocked = !item.ready && !item.done;
        toggle.setAlpha(blocked ? 0.45f : 1f);
        toggle.setContentDescription(blocked ? activity.getString(R.string.waiting)
                : activity.getString(item.done ? R.string.reopen : R.string.complete, item.title));
        toggle.setOnClickListener(view -> {
            // Display the acknowledged state until the core returns its receipt.
            toggle.setChecked(item.done);
            if (blocked) {
                Toast.makeText(activity, R.string.waiting, Toast.LENGTH_SHORT).show();
            } else {
                activity.toggle(item);
            }
        });
        return row;
    }
}
