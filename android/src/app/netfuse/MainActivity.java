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
import android.graphics.Paint;
import android.graphics.drawable.ColorDrawable;
import android.graphics.drawable.InsetDrawable;
import android.graphics.drawable.StateListDrawable;
import android.media.MediaScannerConnection;
import android.net.Uri;
import android.os.Build;
import android.os.Bundle;
import android.os.Handler;
import android.os.Looper;
import android.provider.Settings;
import android.text.Editable;
import android.text.InputType;
import android.text.TextUtils;
import android.text.TextWatcher;
import android.util.TypedValue;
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
import android.widget.Toast;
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
    private Flow flow;
    private final TextView[] status = new TextView[2];
    private TextView total, unit, file, line, news, empty, result;
    private Parts.Icon pause, cancel;
    private Button test, go, clear;
    private LinearLayout downloads, list, settings;
    private ScrollView scroll;
    private final TextView[] tabs = new TextView[2];
    /** Settings are showing instead of the downloads. */
    private boolean inSettings;
    private boolean finished; // some download can be cleared
    private EditText box;
    private final List<Row> rows = new ArrayList<>();
    private final long[] last = {-1, -1};
    private final double[] speed = {0, 0};
    private long sampled, job = -1, current = -1;
    private String waitingUrl; // held back until storage is allowed

    @Override protected void onCreate(Bundle saved) {
        super.onCreate(saved);
        if (Build.VERSION.SDK_INT >= 31) {
            // Android's own way out of the opening icon wipes across black.
            getSplashScreen().setOnExitAnimationListener(v -> v.animate().alpha(0).setDuration(Look.EASE).withEndAction(v::remove));
        }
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
        getWindow().setBackgroundDrawable(new ColorDrawable(look.ground));
        getWindow().setStatusBarColor(look.ground);
        // Android 7 can't draw dark buttons on a light bar.
        getWindow().setNavigationBarColor(Build.VERSION.SDK_INT < 26 ? 0xFF0C1233 : look.ground);
        getWindow().getDecorView().setSystemUiVisibility(dark ? 0 : View.SYSTEM_UI_FLAG_LIGHT_STATUS_BAR | (Build.VERSION.SDK_INT >= 26 ? View.SYSTEM_UI_FLAG_LIGHT_NAVIGATION_BAR : 0));

        if (Build.VERSION.SDK_INT >= 30) {
            int light = android.view.WindowInsetsController.APPEARANCE_LIGHT_STATUS_BARS | android.view.WindowInsetsController.APPEARANCE_LIGHT_NAVIGATION_BARS;
            getWindow().getDecorView().getWindowInsetsController().setSystemBarsAppearance(dark ? 0 : light, light);
        }

        LinearLayout page = column();
        page.setPadding(0, 0, 0, look.px(24));
        page.addView(stage());
        LinearLayout rest = column();
        rest.setPadding(look.px(Look.SIDE), 0, look.px(Look.SIDE), 0);
        rest.addView(now());
        rest.addView(adding(url), margins(FILL, WRAP, 0, 12));
        rest.addView(tabs(), margins(FILL, WRAP, 0, Look.GAP));
        rest.addView(downloads = downloads());
        rest.addView(settings = settings(dark));
        page.addView(rest);
        rows.clear();
        show(inSettings);

        // On tablets and in landscape the page stays a comfortable width.
        FrameLayout frame = new FrameLayout(this);
        int width = Math.min(getResources().getDisplayMetrics().widthPixels, look.px(560));
        frame.addView(page, new FrameLayout.LayoutParams(width, WRAP, Gravity.CENTER_HORIZONTAL));
        int from = scroll == null ? 0 : scroll.getScrollY();
        scroll = new ScrollView(this);
        scroll.setFillViewport(true);
        scroll.addView(frame);
        setContentView(scroll);
        box.clearFocus();
        ScrollView same = scroll;
        scroll.post(() -> same.scrollTo(0, from)); // changing the colours must not move the page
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

    private LinearLayout line() {
        LinearLayout l = new LinearLayout(this);
        l.setGravity(Gravity.CENTER_VERTICAL);
        return l;
    }

    private static LinearLayout.LayoutParams rest() {
        return new LinearLayout.LayoutParams(0, WRAP, 1);
    }

    /** The switches, the speed, and the liquid behind them. */
    private View stage() {
        // Shorter in landscape, so the link box stays on screen.
        boolean low = getResources().getConfiguration().screenHeightDp < 480;
        int head = 112, vesselTop = low ? 150 : 262, vesselBottom = low ? 200 : 362, whole = vesselBottom + (low ? 14 : 26);
        FrameLayout f = new FrameLayout(this);
        flow = new Flow(this, look, 85, vesselTop, vesselBottom);
        f.addView(flow, new FrameLayout.LayoutParams(FILL, look.px(whole)));
        LinearLayout l = new LinearLayout(this);
        l.setPadding(look.px(Look.SIDE), 0, look.px(Look.SIDE), 0);
        l.addView(source(Core.MOBILE), new LinearLayout.LayoutParams(0, FILL, 1));
        LinearLayout middle = column();
        middle.setGravity(Gravity.CENTER_HORIZONTAL);
        total = look.number("0.0");
        total.setSingleLine(true);
        total.setGravity(Gravity.CENTER);
        middle.addView(total, margins(FILL, look.px(70), 0, 16));
        unit = look.text("", look.soft);
        unit.setGravity(Gravity.CENTER);
        middle.addView(unit, margins(FILL, WRAP, 0, 0));
        l.addView(middle, new LinearLayout.LayoutParams(0, FILL, 1));
        l.addView(source(Core.WIFI), new LinearLayout.LayoutParams(0, FILL, 1));
        f.addView(l, new FrameLayout.LayoutParams(FILL, look.px(head)));
        return f;
    }

    /** One connection above its stream. Sized in dp, or the stream would miss the switch. */
    private View source(int link) {
        LinearLayout l = column();
        l.setGravity(Gravity.CENTER_HORIZONTAL);
        TextView name = look.label(NAMES[link]);
        status[link] = look.text("", look.soft);
        for (TextView v : new TextView[] {name, status[link]}) {
            v.setTextSize(TypedValue.COMPLEX_UNIT_DIP, v == name ? Look.BODY : Look.NOTE);
            v.setGravity(Gravity.CENTER);
            v.setSingleLine(true);
        }
        l.addView(name, margins(FILL, look.px(22), 0, 16));
        status[link].setOnClickListener(v -> openNetworkSettings(link));
        l.addView(status[link], margins(FILL, look.px(25), 0, 0));
        Parts.Valve v = new Parts.Valve(this, look, look.link[link], "Use " + NAMES[link], Net.isOn(link));
        v.setOnCheckedChangeListener((b, on) -> {
            Net.setOn(link, on);
            refresh();
        });
        l.addView(v);
        return l;
    }

    /** Under the vessel: what it is filling with. */
    private View now() {
        LinearLayout l = line(), words = column();
        file = look.label("");
        oneLine(file);
        words.addView(file);
        line = look.text("", look.soft);
        words.addView(line, margins(FILL, WRAP, 0, 5));
        l.addView(words, rest());
        pause = new Parts.Icon(this, look);
        pause.setOnClickListener(v -> act(job == current ? "pause" : "resume", current));
        l.addView(pause, new LinearLayout.LayoutParams(look.px(Look.TOUCH), look.px(Look.TOUCH)));
        cancel = new Parts.Icon(this, look);
        cancel.set(Parts.Glyph.CLOSE, "Cancel download");
        cancel.setOnClickListener(v -> act("cancel", current));
        l.addView(cancel, new LinearLayout.LayoutParams(look.px(Look.TOUCH), look.px(Look.TOUCH)));
        l.setMinimumHeight(look.px(48));
        return l;
    }

    /** One box and one button: it pastes while the box is empty, then downloads. */
    private View adding(String url) {
        LinearLayout l = column(), top = line();
        top.setBackground(look.outlined(look.surface, Look.BOX / 2f));
        top.setPadding(0, 0, look.px(6), 0);
        box = new EditText(this);
        box.setHint("Paste a direct link");
        box.setHintTextColor(look.soft);
        box.setSingleLine(true);
        box.setInputType(InputType.TYPE_CLASS_TEXT | InputType.TYPE_TEXT_VARIATION_URI);
        look.style(box, url, look.regular, Look.BODY, look.ink); // the input type resets the typeface
        box.setImeOptions(EditorInfo.IME_ACTION_GO);
        box.setBackground(null);
        box.setPadding(look.px(22), 0, look.px(10), 0);
        box.setMinHeight(look.px(Look.BOX));
        box.setOnEditorActionListener((v, action, e) -> {
            submit();
            return true;
        });
        box.setOnFocusChangeListener((v, on) -> {
            android.graphics.drawable.GradientDrawable d = look.outlined(look.surface, Look.BOX / 2f);
            if (on) d.setStroke(look.px(2), look.both);
            top.setBackground(d);
            top.setPadding(0, 0, look.px(6), 0);
        });
        top.addView(box, rest());
        go = look.button(url.trim().isEmpty() ? "Paste" : "Download", true, v -> {
            if (box.getText().toString().trim().isEmpty()) box.setText(findLink(clipboard()));
            else submit();
        });
        top.addView(go);
        l.addView(top);
        box.addTextChangedListener(new TextWatcher() {
            @Override public void beforeTextChanged(CharSequence s, int a, int b, int c) {}
            @Override public void onTextChanged(CharSequence s, int a, int b, int c) {}
            @Override public void afterTextChanged(Editable s) {
                set(go, s.toString().trim().isEmpty() ? "Paste" : "Download");
            }
        });
        news = look.note("");
        l.addView(news, margins(FILL, WRAP, 0, 10));
        return l;
    }

    private View tabs() {
        LinearLayout l = line();
        String[] names = {"Downloads", "Settings"};
        for (int i = 0; i < 2; i++) {
            boolean second = i == 1;
            TextView t = tabs[i] = new TextView(this);
            look.style(t, names[i], look.semibold, Look.HEADING, look.ink);
            t.setGravity(Gravity.CENTER);
            t.setMinHeight(look.px(Look.TOUCH));
            t.setFocusable(true);
            t.setOnClickListener(v -> show(second));
            l.addView(t, margins(WRAP, WRAP, second ? 24 : 0, 0));
        }
        l.addView(new View(this), new LinearLayout.LayoutParams(0, 1, 1));
        clear = look.button("Clear", false, v -> act("clear", 0));
        clear.setContentDescription("Clear finished downloads");
        l.addView(clear);
        return l;
    }

    private void show(boolean second) {
        inSettings = second;
        for (int i = 0; i < 2; i++) {
            boolean on = second == (i == 1);
            tabs[i].setSelected(on);
            tabs[i].setTextColor(on ? look.ink : look.soft);
            android.graphics.drawable.LayerDrawable d = new android.graphics.drawable.LayerDrawable(new android.graphics.drawable.Drawable[] {look.box(on ? look.both : 0, 1.5f)});
            d.setLayerGravity(0, Gravity.BOTTOM | Gravity.FILL_HORIZONTAL);
            d.setLayerHeight(0, look.px(3));
            d.setLayerInsetBottom(0, look.px(4));
            tabs[i].setBackground(d);
        }
        downloads.setVisibility(second ? View.GONE : View.VISIBLE);
        clear.setVisibility(second || !finished ? View.GONE : View.VISIBLE);
        settings.setVisibility(second ? View.VISIBLE : View.GONE);
    }

    private LinearLayout downloads() {
        LinearLayout l = column();
        empty = look.text("Nothing here yet", look.soft);
        l.addView(empty, margins(WRAP, WRAP, 0, 14));
        list = column();
        l.addView(list);
        return l;
    }

    private LinearLayout settings(boolean dark) {
        LinearLayout l = column(), speed = line();
        l.addView(theme(dark), margins(FILL, WRAP, 0, 8));
        l.addView(units(), margins(FILL, WRAP, 0, 12));
        speed.addView(look.label("Speed test"), rest());
        test = look.button("Test speed", false, v -> {
            Core.send("test", 0, "");
            refresh();
        });
        speed.addView(test);
        l.addView(speed, margins(FILL, WRAP, 0, 12));
        result = look.note("");
        l.addView(result, margins(FILL, WRAP, 0, 6));
        return l;
    }

    private View theme(boolean dark) {
        LinearLayout l = line();
        l.addView(look.label("Dark"), rest());
        Parts.Valve v = new Parts.Valve(this, look, look.both, "Dark", dark);
        v.setOnCheckedChangeListener((b, on) -> {
            Core.setDark(on);
            // Let the switch finish sliding before the colours change.
            handler.removeCallbacks(recolour);
            handler.postDelayed(recolour, Parts.motion() ? Look.EASE + 20 : 0);
        });
        l.addView(v);
        return l;
    }

    /** Cuts a long name short, and shows all of it on a long press. */
    private void oneLine(TextView v) {
        v.setSingleLine(true);
        v.setEllipsize(TextUtils.TruncateAt.END);
        v.setOnLongClickListener(x -> {
            Toast.makeText(this, v.getText(), Toast.LENGTH_LONG).show();
            return true;
        });
    }

    private View units() {
        LinearLayout l = line();
        l.addView(look.label("Show speed in"), rest());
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
        g.setBackground(look.outlined(0, Look.CONTROL_RADIUS));
        g.setPadding(look.px(4), 0, look.px(4), 0);
        boolean now = Core.see().optBoolean("mbps");
        for (int i = 0; i < 2; i++) {
            boolean mbps = i == 1;
            RadioButton b = new RadioButton(this);
            look.style(b, Words.unit(mbps), look.semibold, Look.BODY, look.ink);
            b.setButtonDrawable(null);
            b.setGravity(Gravity.CENTER);
            int[] chosen = {android.R.attr.state_checked};
            StateListDrawable back = new StateListDrawable();
            back.addState(chosen, new InsetDrawable(look.box(look.track, Look.CONTROL_RADIUS - 4), 0, look.px(4), 0, look.px(4)));
            back.addState(new int[0], new ColorDrawable(0));
            b.setBackground(back);
            b.setPadding(look.px(14), 0, look.px(14), 0); // a new background resets it
            b.setTextColor(new ColorStateList(new int[][] {chosen, {}}, new int[] {look.ink, look.soft}));
            b.setId(i + 1);
            g.addView(b, new RadioGroup.LayoutParams(WRAP, look.px(Look.TOUCH)));
        }
        g.check(now ? 2 : 1);
        g.setOnCheckedChangeListener((x, id) -> {
            Core.setMbps(id == 2);
            refresh();
        });
        l.addView(g);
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
        else tell("DownDelta needs storage access to save files on this version of Android.");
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

        boolean anyOnline = false, mbps = s.optBoolean("mbps"), allOff = !Net.isOn(0) && !Net.isOn(1);
        String name = Words.unit(mbps);
        int online = 0;
        boolean[] on = {Net.isOn(0), Net.isOn(1)};
        double sum = 0;
        for (int i = 0; i < 2; i++) {
            boolean up = links.optJSONObject(i).optBoolean("online");
            anyOnline |= up;
            if (up) online++;
            if (!on[i] || running == null && !testing) speed[i] = 0;
            sum += speed[i];
            boolean trouble = on[i] && !(up && Net.works(i));
            set(status[i], !on[i] ? "Off" : !trouble ? Words.speed(speed[i], mbps) + " " + name : up ? "No internet" : i == Core.WIFI ? "Not connected" : "Not available");
            status[i].setClickable(on[i] && !up);
            status[i].setPaintFlags(on[i] && !up ? status[i].getPaintFlags() | Paint.UNDERLINE_TEXT_FLAG : status[i].getPaintFlags() & ~Paint.UNDERLINE_TEXT_FLAG);
        }
        boolean busy = running != null || testing;
        number(Words.speed(sum, mbps));
        set(unit, online > 1 ? name + " together" : name);
        set(test, testing ? "Testing" : "Test speed");
        Look.enable(test, !busy && anyOnline);
        set(result, tested == null ? "Takes 6 seconds and uses up to 80 MB per connection, including mobile data."
                : Words.speed(tested.optDouble("mbps") * 1.25e5, mbps) + " " + name + " together, using " + Words.size(tested.optDouble("used")) + " of data");

        // The running download, or else the one paused last.
        JSONObject e = running == null ? null : DownloadService.find(entries, job);
        for (int i = 0; running == null && i < entries.length(); i++) {
            JSONObject x = entries.optJSONObject(i);
            if (x.optString("state").equals("paused") && (e == null || x.optLong("when") > e.optLong("when"))) e = x;
        }
        current = e == null ? -1 : e.optLong("id");
        pause.setVisibility(e == null ? View.GONE : View.VISIBLE);
        cancel.setVisibility(e == null ? View.GONE : View.VISIBLE);
        if (e != null) {
            boolean stopping = running != null && running.optBoolean("stopping"), paused = running == null;
            set(file, e.optString("name"));
            pause.set(paused ? Parts.Glyph.PLAY : Parts.Glyph.PAUSE, paused ? "Resume" : "Pause");
            Look.enable(pause, !stopping);
            Look.enable(cancel, !stopping);
            String amount = Words.progress(e, 0);
            set(line, stopping ? "Stopping" : allOff ? "No connection on" : paused ? (e.optLong("total") > 0 ? amount + ", paused" : "Paused") : !anyOnline ? "Waiting for a connection" : Words.progress(e, sum));
        } else {
            set(file, "Ready");
            set(line, allOff ? "Switch on a connection to start" : "Paste a link and it fills up here");
        }
        fill(e, on);
        news.setTextColor(message == null ? look.soft : look.ink);
        set(news, message != null ? message.optString("text") : "Saves to your Downloads folder");

        finished = false;
        for (int i = 0; i < entries.length(); i++) {
            String state = entries.optJSONObject(i).optString("state");
            finished |= state.equals("done") || state.equals("cancelled");
        }
        clear.setVisibility(finished && !inSettings ? View.VISIBLE : View.GONE);
        empty.setVisibility(entries.length() == 0 ? View.VISIBLE : View.GONE);
        while (rows.size() > entries.length()) {
            list.removeView(rows.remove(rows.size() - 1).view);
        }
        for (int i = 0; i < entries.length(); i++) {
            if (i == rows.size()) rows.add(new Row());
            rows.get(i).bind(entries.optJSONObject(i));
        }
    }

    /** Fills the vessel with this file, or with a little of each connection at rest. */
    private void fill(JSONObject e, boolean[] on) {
        double total = e == null ? 0 : e.optDouble("total");
        if (total <= 0) {
            boolean phone = on[Core.MOBILE], wifi = on[Core.WIFI];
            flow.set(speed, on, phone || wifi ? Flow.REST : 0, phone && wifi ? 0.5f : phone ? 1 : 0);
            return;
        }
        JSONArray got = e.optJSONArray("got");
        double phone = got == null ? 0 : got.optDouble(0), wifi = got == null ? 0 : got.optDouble(1);
        flow.set(speed, on, (float) Math.min(1, e.optDouble("done") / total), phone + wifi > 0 ? (float) (phone / (phone + wifi)) : got == null ? -1 : 0.5f);
    }

    /** Shows the big number, smaller if it would not fit. */
    private void number(String s) {
        set(total, s);
        float room = total.getWidth() - look.px(4), size = Look.SPEED * look.dp;
        if (room <= 0) return;
        Paint p = new Paint(total.getPaint());
        p.setTextSize(size);
        size *= Math.min(1, room / p.measureText(s));
        if (Math.abs(size - total.getTextSize()) > 1) total.setTextSize(TypedValue.COMPLEX_UNIT_PX, size);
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
        }
    }

    private final class Row {
        final LinearLayout view = line();
        final Parts.Bar bar = new Parts.Bar(MainActivity.this, look, Look.FILE_BAR_RADIUS, look.track);
        final TextView name = look.label(""), detail = look.note("");
        final Parts.Icon main = new Parts.Icon(MainActivity.this, look), more = new Parts.Icon(MainActivity.this, look);
        final Button again = look.button("Try again", false, v -> press());
        JSONObject e;

        Row() {
            LinearLayout words = column();
            oneLine(name);
            detail.setMaxLines(3);
            detail.setEllipsize(TextUtils.TruncateAt.END);
            words.addView(name);
            words.addView(detail, margins(WRAP, WRAP, 0, 5));
            words.addView(bar, margins(FILL, look.px(Look.FILE_BAR), 0, 8));
            LinearLayout.LayoutParams p = rest();
            p.setMargins(0, look.px(10), look.px(8), look.px(10));
            view.addView(words, p);
            view.addView(again);
            view.addView(main, new LinearLayout.LayoutParams(look.px(Look.TOUCH), look.px(Look.TOUCH)));
            view.addView(more, new LinearLayout.LayoutParams(look.px(Look.TOUCH), look.px(Look.TOUCH)));
            main.setOnClickListener(v -> press());
            more.setOnClickListener(this::menu);
            list.addView(view);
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
            bar.file(e);
            bar.setVisibility(done || state().equals("cancelled") || e.optLong("total") <= 0 ? View.GONE : View.VISIBLE);
            again.setVisibility(bad ? View.VISIBLE : View.GONE);
            again.setContentDescription("Try again " + e.optString("name"));
            main.setVisibility(bad ? View.GONE : View.VISIBLE);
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
