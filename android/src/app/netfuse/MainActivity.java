package app.netfuse;

import android.Manifest;
import android.app.Activity;
import android.app.AlertDialog;
import android.content.ActivityNotFoundException;
import android.content.ClipData;
import android.content.ClipboardManager;
import android.content.Context;
import android.content.Intent;
import android.content.pm.PackageManager;
import android.content.res.ColorStateList;
import android.graphics.Color;
import android.graphics.drawable.ColorDrawable;
import android.graphics.drawable.GradientDrawable;
import android.graphics.drawable.StateListDrawable;
import android.media.MediaScannerConnection;
import android.net.Uri;
import android.os.Build;
import android.os.Bundle;
import android.os.Handler;
import android.os.Looper;
import android.provider.Settings;
import android.text.InputType;
import android.text.TextUtils;
import android.view.Gravity;
import android.view.MotionEvent;
import android.view.View;
import android.view.inputmethod.EditorInfo;
import android.view.inputmethod.InputMethodManager;
import android.widget.Button;
import android.widget.EditText;
import android.widget.FrameLayout;
import android.widget.LinearLayout;
import android.widget.PopupMenu;
import android.widget.RadioButton;
import android.widget.RadioGroup;
import android.widget.ScrollView;
import android.widget.TextView;
import java.util.ArrayList;
import java.util.List;
import java.util.regex.Matcher;
import java.util.regex.Pattern;
import org.json.JSONArray;
import org.json.JSONObject;

public final class MainActivity extends Activity {
    private static final String[] NAMES = {"Wi-Fi", "Mobile data"};
    private static final int FILL = LinearLayout.LayoutParams.MATCH_PARENT, WRAP = LinearLayout.LayoutParams.WRAP_CONTENT;
    private static final long EVERY = 500;

    private final Handler handler = new Handler(Looper.getMainLooper());
    private final Runnable tick = this::tick;
    private final Runnable recolour = this::recolour;
    private Look look;
    private Parts.Streams streams;
    private Parts.Tank tank;
    private final TextView[] status = new TextView[2];
    private TextView total, unit, line, empty;
    private Button test, download, pause, cancel;
    private LinearLayout list;
    private EditText box;
    private final List<Row> rows = new ArrayList<>();
    private final long[] last = {-1, -1};
    private final double[] speed = {0, 0};
    private double fastest = 1_000_000;
    private long sampled, job = -1;
    private String waitingUrl; // held back until storage is allowed

    @Override protected void onCreate(Bundle saved) {
        super.onCreate(saved);
        Core.init(this);
        build(saved == null ? "" : saved.getString("url", ""));
        if (saved == null) receive(getIntent());
    }

    @Override protected void onNewIntent(Intent i) {
        receive(i);
    }

    @Override protected void onSaveInstanceState(Bundle out) {
        super.onSaveInstanceState(out);
        out.putString("url", box.getText().toString());
    }

    @Override protected void onStart() {
        super.onStart();
        Net.setVisible(true);
        last[0] = last[1] = -1;
        tick();
    }

    @Override protected void onStop() {
        super.onStop();
        handler.removeCallbacks(tick);
        Net.setVisible(false);
    }

    /** Takes a link shared from another app. */
    private void receive(Intent i) {
        if (i == null || !Intent.ACTION_SEND.equals(i.getAction())) return;
        String url = findLink(i.getStringExtra(Intent.EXTRA_TEXT));
        if (!url.isEmpty()) box.setText(url);
    }

    private static String findLink(CharSequence text) {
        if (text == null) return "";
        Matcher m = Pattern.compile("https?://\\S+").matcher(text);
        return m.find() ? m.group() : text.toString().trim();
    }

    // ---- Layout

    private void build(String url) {
        boolean dark = Core.see().optBoolean("dark");
        setTheme(dark ? R.style.App_Dark : R.style.App);
        look = new Look(this, dark);
        getWindow().setBackgroundDrawable(new GradientDrawable(GradientDrawable.Orientation.TOP_BOTTOM, new int[] {look.top, look.mist}));
        getWindow().setStatusBarColor(look.top);
        getWindow().setNavigationBarColor(Build.VERSION.SDK_INT < 26 && !dark ? Color.BLACK : look.mist);
        getWindow().getDecorView().setSystemUiVisibility(dark ? 0 : View.SYSTEM_UI_FLAG_LIGHT_STATUS_BAR | (Build.VERSION.SDK_INT >= 26 ? View.SYSTEM_UI_FLAG_LIGHT_NAVIGATION_BAR : 0));

        LinearLayout page = column();
        page.setPadding(0, 0, 0, look.px(24));
        page.addView(hero(), new LinearLayout.LayoutParams(FILL, look.px(300)));
        page.addView(tank(url), inset(0));
        page.addView(options(dark), inset(14));
        page.addView(units(), inset(6));
        page.addView(header(), inset(14));
        list = column();
        page.addView(list, inset(0));
        rows.clear();

        // On tablets and in landscape the page stays a comfortable width.
        FrameLayout frame = new FrameLayout(this);
        int width = Math.min(getResources().getDisplayMetrics().widthPixels, look.px(560));
        frame.addView(page, new FrameLayout.LayoutParams(width, WRAP, Gravity.CENTER_HORIZONTAL));
        ScrollView scroll = new ScrollView(this);
        // Lets the coloured light spill past the page edge.
        page.setClipChildren(false);
        page.setClipToPadding(false);
        frame.setClipChildren(false);
        scroll.setFillViewport(true);
        scroll.addView(frame);
        setContentView(scroll);
        box.clearFocus();
    }

    private void recolour() {
        build(box.getText().toString());
        refresh();
    }

    @Override public void onConfigurationChanged(android.content.res.Configuration c) {
        super.onConfigurationChanged(c);
        build(box.getText().toString());
        refresh();
    }

    private LinearLayout column() {
        LinearLayout l = new LinearLayout(this);
        l.setOrientation(LinearLayout.VERTICAL);
        return l;
    }

    private LinearLayout.LayoutParams margins(int w, int h, int left, int top) {
        LinearLayout.LayoutParams p = new LinearLayout.LayoutParams(w, h);
        p.setMargins(look.px(left), look.px(top), 0, 0);
        return p;
    }

    private LinearLayout.LayoutParams inset(int top) {
        LinearLayout.LayoutParams p = margins(FILL, WRAP, 16, top);
        p.rightMargin = look.px(16);
        return p;
    }

    private View hero() {
        FrameLayout f = new FrameLayout(this);
        f.setClipChildren(false);
        streams = new Parts.Streams(this, look, 116);
        f.addView(streams, new FrameLayout.LayoutParams(FILL, FILL));
        for (int i = 0; i < 2; i++) {
            int link = i;
            LinearLayout c = column();
            c.setGravity(Gravity.CENTER_HORIZONTAL);
            c.addView(look.text(NAMES[i], 18, look.ink), new LinearLayout.LayoutParams(WRAP, WRAP));
            status[i] = look.text("", 13.5f, look.soft);
            status[i].setGravity(Gravity.CENTER);
            status[i].setPadding(0, look.px(5), 0, 0);
            status[i].setOnClickListener(v -> openNetworkSettings(link));
            c.addView(status[i], new LinearLayout.LayoutParams(WRAP, WRAP));
            Parts.Valve v = new Parts.Valve(this, look, Look.LINK[i], "Use " + NAMES[i], Net.isOn(i));
            v.setOnCheckedChangeListener((b, on) -> {
                Net.setOn(link, on);
                refresh();
            });
            c.addView(v, new LinearLayout.LayoutParams(WRAP, WRAP));
            FrameLayout.LayoutParams p = new FrameLayout.LayoutParams(look.px(148), look.px(116), i == Core.MOBILE ? Gravity.LEFT : Gravity.RIGHT);
            p.topMargin = 0;
            c.setPadding(0, look.px(20), 0, 0);
            f.addView(c, p);
        }
        LinearLayout middle = column();
        middle.setGravity(Gravity.CENTER_HORIZONTAL);
        total = look.text("0.0", 44, look.ink);
        unit = look.text("", 14, look.soft);
        unit.setGravity(Gravity.CENTER);
        unit.setMaxWidth(look.px(120));
        middle.addView(total, new LinearLayout.LayoutParams(WRAP, WRAP));
        middle.addView(unit, new LinearLayout.LayoutParams(WRAP, WRAP));
        FrameLayout.LayoutParams p = new FrameLayout.LayoutParams(WRAP, WRAP, Gravity.CENTER_HORIZONTAL);
        p.topMargin = look.px(84);
        f.addView(middle, p);
        return f;
    }

    private View tank(String url) {
        tank = new Parts.Tank(this, look);
        tank.setPadding(look.px(18), look.px(18), look.px(18), look.px(18));
        box = new EditText(this);
        look.style(box, 16, look.ink);
        box.setHint("Paste a direct link to a file");
        box.setHintTextColor(look.soft);
        box.setSingleLine(true);
        box.setInputType(InputType.TYPE_CLASS_TEXT | InputType.TYPE_TEXT_VARIATION_URI);
        look.style(box, 16, look.ink); // the input type resets the typeface
        box.setImeOptions(EditorInfo.IME_ACTION_GO);
        box.setBackground(look.round(look.field, 10));
        box.setPadding(look.px(14), 0, look.px(14), 0);
        box.setText(url);
        box.setOnEditorActionListener((v, action, e) -> {
            submit();
            return true;
        });
        tank.addView(box, new LinearLayout.LayoutParams(FILL, look.px(50)));

        LinearLayout buttons = new LinearLayout(this);
        Button paste = look.button("Paste", false, v -> box.setText(findLink(clipboard())));
        download = look.button("Download", true, v -> submit());
        buttons.addView(paste, new LinearLayout.LayoutParams(0, WRAP, 2));
        LinearLayout.LayoutParams p = new LinearLayout.LayoutParams(0, WRAP, 3);
        p.leftMargin = look.px(10);
        buttons.addView(download, p);
        tank.addView(buttons, margins(FILL, WRAP, 0, 12));

        line = look.text("", 15, look.ink);
        line.setAccessibilityLiveRegion(View.ACCESSIBILITY_LIVE_REGION_NONE);
        line.setMinHeight(look.px(20));
        tank.addView(line, margins(FILL, WRAP, 0, 16));
        LinearLayout running = new LinearLayout(this);
        pause = look.button("Pause", false, v -> act("pause", job));
        cancel = look.button("Cancel", false, v -> act("cancel", job));
        running.addView(pause, new LinearLayout.LayoutParams(0, WRAP, 1));
        p = new LinearLayout.LayoutParams(0, WRAP, 1);
        p.leftMargin = look.px(10);
        running.addView(cancel, p);
        tank.addView(running, margins(FILL, WRAP, 0, 12));
        return tank;
    }

    private View options(boolean dark) {
        LinearLayout l = new LinearLayout(this);
        l.setGravity(Gravity.CENTER_VERTICAL);
        test = look.button("Test speed", false, v -> {
            Core.send("test", 0, "");
            refresh();
        });
        l.addView(test);
        l.addView(new View(this), new LinearLayout.LayoutParams(0, 1, 1));
        l.addView(look.text("Dark", 15.5f, look.ink));
        Parts.Valve v = new Parts.Valve(this, look, Look.LAGOON, "Dark", dark);
        v.setOnCheckedChangeListener((b, on) -> {
            Core.setDark(on);
            // Let the switch finish sliding before the colours change.
            handler.removeCallbacks(recolour);
            handler.postDelayed(recolour, Parts.motion() ? 220 : 0);
        });
        l.addView(v, margins(WRAP, WRAP, 4, 0));
        return l;
    }

    private View units() {
        LinearLayout l = new LinearLayout(this);
        l.setGravity(Gravity.CENTER_VERTICAL);
        l.addView(look.text("Show speed in", 15.5f, look.ink), new LinearLayout.LayoutParams(0, WRAP, 1));
        RadioGroup g = new RadioGroup(this) {
            private float downX;

            /** Sliding across picks the side the finger ends on. */
            @Override public boolean dispatchTouchEvent(MotionEvent e) {
                if (e.getActionMasked() == MotionEvent.ACTION_DOWN) downX = e.getX();
                boolean slid = e.getActionMasked() == MotionEvent.ACTION_UP && Math.abs(e.getX() - downX) > look.px(12);
                boolean used = super.dispatchTouchEvent(e);
                if (slid) check(e.getX() < getWidth() / 2f ? 1 : 2);
                return used;
            }
        };
        g.setOrientation(LinearLayout.HORIZONTAL);
        g.setBackground(look.round(look.shine(look.dark ? 170 : 215), 20));
        boolean now = Core.see().optBoolean("mbps");
        for (int i = 0; i < 2; i++) {
            boolean mbps = i == 1;
            RadioButton b = new RadioButton(this);
            look.style(b, 14.5f, look.ink);
            b.setText(Words.unit(mbps));
            b.setButtonDrawable(null);
            b.setGravity(Gravity.CENTER);
            b.setPadding(look.px(16), 0, look.px(16), 0);
            int[] chosen = {android.R.attr.state_checked};
            StateListDrawable back = new StateListDrawable();
            back.addState(chosen, look.round(Look.LAGOON, 20));
            back.addState(new int[0], new ColorDrawable(0));
            b.setBackground(back);
            b.setTextColor(new ColorStateList(new int[][] {chosen, {}}, new int[] {Color.WHITE, look.soft}));
            b.setId(i + 1);
            g.addView(b, new RadioGroup.LayoutParams(WRAP, look.px(40)));
        }
        g.check(now ? 2 : 1);
        g.setOnCheckedChangeListener((x, id) -> {
            Core.setMbps(id == 2);
            refresh();
        });
        l.addView(g);
        return l;
    }

    private View header() {
        LinearLayout l = new LinearLayout(this);
        l.setGravity(Gravity.CENTER_VERTICAL);
        LinearLayout words = column();
        words.addView(look.text("Downloads", 19, look.ink));
        empty = look.text("", 13, look.soft);
        words.addView(empty, margins(WRAP, WRAP, 0, 5));
        l.addView(words, new LinearLayout.LayoutParams(0, WRAP, 1));
        Parts.Icon more = new Parts.Icon(this, look);
        more.set(Parts.Glyph.DOTS, "List options");
        more.setOnClickListener(v -> {
            PopupMenu m = new PopupMenu(this, v);
            m.getMenu().add("Clear finished").setOnMenuItemClickListener(i -> act("clear", 0));
            m.show();
        });
        l.addView(more, new LinearLayout.LayoutParams(look.px(44), look.px(48)));
        return l;
    }

    // ---- Actions

    private void submit() {
        String url = findLink(box.getText());
        if (url.isEmpty()) return;
        ((InputMethodManager) getSystemService(Context.INPUT_METHOD_SERVICE)).hideSoftInputFromWindow(box.getWindowToken(), 0);
        if (Build.VERSION.SDK_INT <= 29 && checkSelfPermission(Manifest.permission.WRITE_EXTERNAL_STORAGE) != PackageManager.PERMISSION_GRANTED) {
            waitingUrl = url;
            requestPermissions(new String[] {Manifest.permission.WRITE_EXTERNAL_STORAGE}, 1);
            return;
        }
        if (Build.VERSION.SDK_INT >= 33 && checkSelfPermission(Manifest.permission.POST_NOTIFICATIONS) != PackageManager.PERMISSION_GRANTED) {
            requestPermissions(new String[] {Manifest.permission.POST_NOTIFICATIONS}, 2); // downloads work either way
        }
        add(url);
    }

    private void add(String url) {
        Core.send("add", 0, url);
        if (url.startsWith("http")) box.setText("");
        box.clearFocus();
        keepRunning();
        refresh();
    }

    @Override public void onRequestPermissionsResult(int code, String[] what, int[] granted) {
        if (code != 1 || waitingUrl == null) return;
        if (granted.length > 0 && granted[0] == PackageManager.PERMISSION_GRANTED) add(waitingUrl);
        else tell("NetFuse needs storage access to save files on this version of Android.");
        waitingUrl = null;
    }

    private boolean act(String op, long id) {
        Core.send(op, id, "");
        keepRunning();
        refresh();
        return true;
    }

    /** Moves a running download into the service, so it survives leaving the app. */
    private void keepRunning() {
        if (Core.see().isNull("job")) return;
        Intent i = new Intent(this, DownloadService.class);
        if (Build.VERSION.SDK_INT >= 26) startForegroundService(i);
        else startService(i);
    }

    private CharSequence clipboard() {
        ClipData c = ((ClipboardManager) getSystemService(Context.CLIPBOARD_SERVICE)).getPrimaryClip();
        return c == null || c.getItemCount() == 0 ? "" : c.getItemAt(0).coerceToText(this);
    }

    private void relink(long id) {
        EditText e = new EditText(this);
        e.setSingleLine(true);
        e.setHint("New link to the same file");
        String copied = findLink(clipboard());
        if (copied.startsWith("http")) e.setText(copied);
        FrameLayout f = new FrameLayout(this);
        f.setPadding(look.px(20), look.px(8), look.px(20), 0);
        f.addView(e);
        new AlertDialog.Builder(this).setTitle("Continue with a new link").setView(f)
                .setPositiveButton("Continue", (d, w) -> {
                    Core.send("relink", id, findLink(e.getText()));
                    keepRunning();
                    refresh();
                })
                .setNegativeButton("Cancel", null).show();
    }

    private void open(String path, boolean share) {
        MediaScannerConnection.scanFile(this, new String[] {path}, null, (p, uri) -> runOnUiThread(() -> {
            if (uri == null) {
                tell("The file is no longer in Downloads.");
                return;
            }
            String type = getContentResolver().getType(uri);
            if (type == null) type = "*/*";
            Intent i = share ? new Intent(Intent.ACTION_SEND).setType(type).putExtra(Intent.EXTRA_STREAM, uri) : new Intent(Intent.ACTION_VIEW).setDataAndType(uri, type);
            i.setClipData(ClipData.newRawUri("", uri));
            i.addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION);
            try {
                startActivity(share ? Intent.createChooser(i, null) : i);
            } catch (ActivityNotFoundException | SecurityException e) {
                tell("No app on this phone can open this file. It is saved in Downloads.");
            }
        }));
    }

    private void openNetworkSettings(int link) {
        String panel = Build.VERSION.SDK_INT >= 29 ? Settings.Panel.ACTION_INTERNET_CONNECTIVITY : link == Core.WIFI ? Settings.ACTION_WIFI_SETTINGS : Settings.ACTION_WIRELESS_SETTINGS;
        try {
            startActivity(new Intent(panel));
        } catch (ActivityNotFoundException e) {
            tell("Open the phone's network settings to connect.");
        }
    }

    private void tell(String text) {
        new AlertDialog.Builder(this).setMessage(text).setPositiveButton("OK", null).show();
    }

    // ---- Updates

    private void tick() {
        handler.removeCallbacks(tick);
        refresh();
        handler.postDelayed(tick, EVERY);
    }

    private static void set(TextView v, String s) {
        if (!TextUtils.equals(v.getText(), s)) v.setText(s);
    }

    private void refresh() {
        JSONObject s = Core.see();
        JSONArray links = s.optJSONArray("links"), entries = s.optJSONArray("entries");
        JSONObject running = s.optJSONObject("job"), message = s.optJSONObject("message"), tested = s.optJSONObject("tested");
        boolean testing = s.optBoolean("testing");
        job = running == null ? -1 : running.optLong("id");
        measure(links);

        boolean anyOnline = false, mbps = s.optBoolean("mbps");
        String name = Words.unit(mbps);
        int online = 0;
        for (int i = 0; i < 2; i++) {
            boolean on = Net.isOn(i), up = links.optJSONObject(i).optBoolean("online");
            anyOnline |= up;
            if (up) online++;
            set(status[i], !on ? "Off" : !up ? (i == Core.WIFI ? "Not connected" : "Not available") : !Net.works(i) ? "No internet" : Words.speed(speed[i], mbps) + " " + name);
            status[i].setClickable(on && !up);
            status[i].setTextColor(on && !(up && Net.works(i)) ? look.alert : look.soft);
            streams.on[i] = up;
            streams.fill[i] = speed[i] == 0 ? 0 : (float) Math.max(0.12, speed[i] / fastest);
        }
        streams.invalidate();
        boolean busy = running != null || testing;
        double sum = speed[0] + speed[1];
        if (!busy && tested != null && sum == 0) {
            set(total, Words.speed(tested.optDouble("mbps") * 1.25e5, mbps));
            set(unit, name + " tested\nUsed " + Words.size(tested.optDouble("used")));
        } else {
            set(total, Words.speed(sum, mbps));
            set(unit, online > 1 ? name + " together" : name);
        }
        set(test, testing ? "Testing" : "Test speed");
        Look.enable(test, !busy && anyOnline);

        JSONObject e = running == null ? null : DownloadService.find(entries, job);
        ((View) pause.getParent()).setVisibility(e == null ? View.GONE : View.VISIBLE);
        if (e != null) {
            double all = links.optJSONObject(0).optDouble("share") + links.optJSONObject(1).optDouble("share");
            tank.share = all > 0 ? (float) (links.optJSONObject(Core.MOBILE).optDouble("share") / all) : tank.share;
            tank.level = (float) (e.optDouble("done") / Math.max(1, e.optLong("total")));
            boolean stopping = running.optBoolean("stopping");
            Look.enable(pause, !stopping);
            Look.enable(cancel, !stopping);
            line.setTextColor(look.ink);
            set(line, stopping ? "Stopping" : !anyOnline ? "Waiting for a connection" : Words.progress(e, sum));
        } else {
            tank.level = 0;
            boolean bad = message != null && message.optBoolean("bad");
            line.setTextColor(bad ? look.alert : message == null ? look.soft : look.ink);
            set(line, message != null ? message.optString("text") : "Saves to your Downloads folder");
        }
        tank.moving = e != null && sum > 0;
        tank.invalidate();

        set(empty, entries.length() == 0 ? "Nothing yet" : "");
        empty.setVisibility(entries.length() == 0 ? View.VISIBLE : View.GONE);
        while (rows.size() > entries.length()) {
            list.removeView(rows.remove(rows.size() - 1).view);
        }
        for (int i = 0; i < entries.length(); i++) {
            if (i == rows.size()) rows.add(new Row());
            rows.get(i).bind(entries.optJSONObject(i));
        }
    }

    private void measure(JSONArray links) {
        long now = android.os.SystemClock.elapsedRealtime();
        double dt = (now - sampled) / 1000.0;
        if (dt < 0.4 && last[0] >= 0) return;
        sampled = now;
        for (int i = 0; i < 2; i++) {
            long bytes = links.optJSONObject(i).optLong("bytes");
            speed[i] = last[i] < 0 ? 0 : speed[i] * 0.4 + (bytes - last[i]) / dt * 0.6;
            if (speed[i] < 6000) speed[i] = 0;
            last[i] = bytes;
            fastest = Math.max(fastest, speed[i]);
        }
    }

    private final class Row {
        final LinearLayout view = new LinearLayout(MainActivity.this);
        final Parts.Vial vial = new Parts.Vial(MainActivity.this, look);
        final TextView name = look.text("", 15.5f, look.ink), detail = look.text("", 13, look.soft);
        final Parts.Icon main = new Parts.Icon(MainActivity.this, look), more = new Parts.Icon(MainActivity.this, look);
        JSONObject e;

        Row() {
            view.setGravity(Gravity.CENTER_VERTICAL);
            view.addView(vial, new LinearLayout.LayoutParams(look.px(10), look.px(36)));
            LinearLayout words = column();
            name.setSingleLine(true);
            name.setEllipsize(TextUtils.TruncateAt.MIDDLE);
            detail.setMaxLines(2);
            detail.setEllipsize(TextUtils.TruncateAt.END);
            words.addView(name);
            words.addView(detail, margins(WRAP, WRAP, 0, 4));
            LinearLayout.LayoutParams p = new LinearLayout.LayoutParams(0, WRAP, 1);
            p.setMargins(look.px(14), 0, look.px(6), 0);
            view.addView(words, p);
            view.addView(main, new LinearLayout.LayoutParams(look.px(48), look.px(48)));
            view.addView(more, new LinearLayout.LayoutParams(look.px(44), look.px(48)));
            main.setOnClickListener(v -> press());
            more.setOnClickListener(this::menu);
            view.setMinimumHeight(look.px(64));
            list.addView(view, new LinearLayout.LayoutParams(FILL, WRAP));
        }

        String state() {
            return e.optString("state");
        }

        void bind(JSONObject e) {
            this.e = e;
            boolean done = state().equals("done"), bad = state().equals("failed");
            set(name, e.optString("name"));
            name.setTextColor(state().equals("cancelled") ? look.soft : look.ink);
            set(detail, Words.state(e));
            detail.setTextColor(bad ? look.alert : look.soft);
            vial.set(done ? 1 : (float) (e.optDouble("done") / Math.max(1, e.optLong("total"))), bad ? look.alert : Look.LAGOON);
            boolean live = state().equals("active") || state().equals("waiting");
            String label = done ? "Open " : live ? "Pause " : "Resume ";
            main.set(done ? Parts.Glyph.OPEN : live ? Parts.Glyph.PAUSE : Parts.Glyph.PLAY, label + e.optString("name"));
            more.set(Parts.Glyph.DOTS, "More for " + e.optString("name"));
        }

        void press() {
            long id = e.optLong("id");
            switch (state()) {
                case "done": open(e.optString("path"), false); break;
                case "active": case "waiting": act("pause", id); break;
                case "failed":
                    if (e.optString("why").contains("expired")) {
                        relink(id);
                        break;
                    } // otherwise try again
                default: act("resume", id);
            }
        }

        void menu(View at) {
            long id = e.optLong("id");
            String path = e.optString("path");
            PopupMenu m = new PopupMenu(MainActivity.this, at);
            if (state().equals("done")) {
                item(m, "Open", () -> open(path, false));
                item(m, "Share", () -> open(path, true));
                item(m, "Remove from list", () -> act("remove", id));
            } else if (state().equals("active")) {
                item(m, "Pause", () -> act("pause", id));
                item(m, "Cancel", () -> act("cancel", id));
            } else {
                if (state().equals("waiting")) item(m, "Pause", () -> act("pause", id));
                else {
                    item(m, "Resume", () -> act("resume", id));
                    item(m, "New link", () -> relink(id));
                    item(m, "Start again", () -> act("restart", id));
                }
                item(m, e.optLong("done") > 0 ? "Remove and delete unfinished file" : "Remove from list", () -> act("remove", id));
            }
            m.show();
        }

        private void item(PopupMenu m, String text, Runnable run) {
            m.getMenu().add(text).setOnMenuItemClickListener(i -> {
                run.run();
                return true;
            });
        }
    }
}
