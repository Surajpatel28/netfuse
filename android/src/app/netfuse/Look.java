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
 * Every colour, size and font of the app. Matches src/theme.rs.
 * Coral to magenta is always mobile data, turquoise to cobalt is always Wi-Fi,
 * and violet, where they meet, is both together.
 */
final class Look {
    static final int NOTIFICATION = 0xFF5B35E0;
    static final float BODY = 15, NOTE = 14, HEADING = 18, SPEED = 56;
    static final float CONTROL_RADIUS = 22, FILE_BAR = 4, FILE_BAR_RADIUS = 2;
    /** Height of buttons, and the least size of anything to tap. */
    static final int TOUCH = 44;
    /** Height of the link box. */
    static final int BOX = 56;
    static final float SWITCH_WIDTH = 56, SWITCH_HEIGHT = 30;
    static final int SIDE = 20, GAP = 16;
    static final long EASE = 200;

    final boolean dark;
    final int ground, surface, control, track, border, ink, soft, both, onBoth, off;
    /** By link, Wi-Fi then mobile data: the flat colour, then the liquid's top and bottom. */
    final int[] link, top, low;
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
        ground = dark ? 0xFF0C1233 : 0xFFE9EDFB;
        surface = dark ? 0xFF151D49 : 0xFFFAFBFF;
        control = dark ? 0xFF29336B : 0xFFD9DFF6;
        track = dark ? 0xFF38437F : 0xFFC8D0EE;
        border = dark ? 0xFF7C87BE : 0xFF6C76A6;
        ink = dark ? 0xFFF1F3FF : 0xFF141A42;
        soft = dark ? 0xFFB0B9E2 : 0xFF4B5484;
        both = dark ? 0xFFA48DFF : 0xFF5B35E0;
        onBoth = dark ? 0xFF0C1233 : 0xFFFFFFFF;
        off = dark ? 0xFF59649C : 0xFF7F88B0;
        link = dark ? new int[] {0xFF38B6F2, 0xFFFF6480} : new int[] {0xFF1580D2, 0xFFE62E68};
        top = dark ? new int[] {0xFF2FE6CD, 0xFFFF8F5E} : new int[] {0xFF10BDB6, 0xFFFF7347};
        low = dark ? new int[] {0xFF3670FF, 0xFFFF2F8E} : new int[] {0xFF2250E4, 0xFFDB1478};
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

    /** Sized in dp: already huge, and it has to fit between the switches. */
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

    GradientDrawable outlined(int fill, float radius) {
        GradientDrawable d = box(fill, radius);
        d.setStroke(Math.max(1, px(1)), border);
        return d;
    }

    Button button(String s, boolean primary, View.OnClickListener click) {
        Button b = style(new Button(context), s, semibold, BODY, primary ? onBoth : ink);
        b.setAllCaps(false);
        b.setStateListAnimator(null);
        b.setGravity(Gravity.CENTER);
        b.setMinWidth(0);
        b.setMinimumWidth(0);
        b.setMinHeight(px(TOUCH));
        b.setMinimumHeight(px(TOUCH));
        b.setPadding(px(16), 0, px(16), 0);
        b.setBackground(new RippleDrawable(ColorStateList.valueOf(0x33808080), box(primary ? both : control, CONTROL_RADIUS), box(-1, CONTROL_RADIUS)));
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
