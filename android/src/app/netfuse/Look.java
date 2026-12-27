package app.netfuse;

import android.content.Context;
import android.content.res.ColorStateList;
import android.graphics.Typeface;
import android.graphics.drawable.GradientDrawable;
import android.graphics.drawable.RippleDrawable;
import android.util.TypedValue;
import android.view.Gravity;
import android.view.View;
import android.widget.Button;
import android.widget.TextView;

/**
 * "Quiet utility": every colour, size and font of the app. Matches src/theme.rs.
 * Amber is always mobile data and blue is always Wi-Fi; nothing else uses them.
 */
final class Look {
    static final int NOTIFICATION = 0xFF1D1E20;
    static final float BODY = 15, NOTE = 14, HEADING = 20, SPEED = 60;
    static final float PANEL_RADIUS = 12, CONTROL_RADIUS = 8;
    static final float SPEED_BAR = 14, SPEED_BAR_RADIUS = 4, FILE_BAR = 6, FILE_BAR_RADIUS = 3;
    /** Height of buttons and inputs, and the least size of anything to tap. */
    static final int TOUCH = 44;
    static final float SWITCH_WIDTH = 56, SWITCH_HEIGHT = 30;
    static final int SIDE = 20, GAP = 16;
    static final long EASE = 200;

    final boolean dark;
    final int ground, surface, control, track, divider, border, ink, soft, off;
    /** By link: Wi-Fi, then mobile data. */
    final int[] link;
    final float dp;
    final Typeface regular, semibold;
    private final Context context;

    Look(Context c, boolean dark) {
        context = c;
        this.dark = dark;
        dp = c.getResources().getDisplayMetrics().density;
        // Both files have their digits set to one width, so numbers don't jump.
        regular = Typeface.createFromAsset(c.getAssets(), "InstrumentSans-Regular.ttf");
        semibold = Typeface.createFromAsset(c.getAssets(), "InstrumentSans-SemiBold.ttf");
        ground = dark ? 0xFF1D1E20 : 0xFFFFFFFF;
        surface = dark ? 0xFF292B2E : 0xFFF1F2F3;
        control = dark ? 0xFF3A3D41 : 0xFFE3E5E7;
        track = dark ? 0xFF4A4D52 : 0xFFD3D6D9;
        divider = dark ? 0xFF3A3D41 : 0xFFDADDE0;
        border = 0xFF7C8086;
        ink = dark ? 0xFFF1F1EF : 0xFF1D1E20;
        soft = dark ? 0xFFB9BBBE : 0xFF5A5E63;
        off = dark ? 0xFF6A6D72 : 0xFF7C8086;
        link = new int[] {dark ? 0xFF78AEFF : 0xFF1F63D6, dark ? 0xFFFFB65E : 0xFFC46A00};
    }

    int px(float n) {
        return Math.round(n * dp);
    }

    TextView text(String s, int color) {
        return style(new TextView(context), s, regular, BODY, color);
    }

    TextView label(String s) {
        return style(new TextView(context), s, semibold, BODY, ink);
    }

    TextView note(String s) {
        return style(new TextView(context), s, regular, NOTE, soft);
    }

    TextView heading(String s) {
        return style(new TextView(context), s, semibold, HEADING, ink);
    }

    /** Sized in dp: already huge, and it has to share its line with a button. */
    TextView number(String s) {
        TextView v = style(new TextView(context), s, semibold, SPEED, ink);
        v.setTextSize(TypedValue.COMPLEX_UNIT_DIP, SPEED);
        return v;
    }

    <T extends TextView> T style(T v, String s, Typeface face, float size, int color) {
        v.setTypeface(face);
        v.setTextSize(size);
        v.setTextColor(color);
        v.setIncludeFontPadding(false);
        v.setText(s);
        return v;
    }

    GradientDrawable box(int color, float radius) {
        GradientDrawable d = new GradientDrawable();
        d.setColor(color);
        d.setCornerRadius(radius * dp);
        return d;
    }

    GradientDrawable outlined() {
        GradientDrawable d = box(0, CONTROL_RADIUS);
        d.setStroke(Math.max(1, px(1)), border);
        return d;
    }

    Button button(String s, boolean primary, View.OnClickListener click) {
        Button b = style(new Button(context), s, semibold, BODY, primary ? ground : ink);
        b.setAllCaps(false);
        b.setStateListAnimator(null);
        b.setGravity(Gravity.CENTER);
        b.setMinWidth(0);
        b.setMinimumWidth(0);
        b.setMinHeight(px(TOUCH));
        b.setMinimumHeight(px(TOUCH));
        b.setPadding(px(16), 0, px(16), 0);
        b.setBackground(new RippleDrawable(ColorStateList.valueOf(0x33808080), box(primary ? ink : control, CONTROL_RADIUS), box(-1, CONTROL_RADIUS)));
        b.setOnClickListener(click);
        return b;
    }

    static int mix(int a, int b, float t) {
        int c = 0xFF;
        for (int shift = 16; shift >= 0; shift -= 8) {
            int x = a >> shift & 255, y = b >> shift & 255;
            c = c << 8 | Math.round(x + (y - x) * t);
        }
        return c;
    }

    static void enable(View v, boolean on) {
        if (v.isEnabled() == on) return;
        v.setEnabled(on);
        v.setAlpha(on ? 1f : 0.45f);
    }
}
