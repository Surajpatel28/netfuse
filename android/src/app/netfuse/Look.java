package app.netfuse;

import android.content.Context;
import android.content.res.ColorStateList;
import android.graphics.Color;
import android.graphics.Typeface;
import android.graphics.drawable.GradientDrawable;
import android.graphics.drawable.RippleDrawable;
import android.view.Gravity;
import android.view.View;
import android.widget.Button;
import android.widget.TextView;

/** Colours and small parts. Matches src/theme.rs. */
final class Look {
    static final int RASPBERRY = 0xFFDE3E76, LAGOON = 0xFF0A8EA0;
    static final int[] LINK = {LAGOON, RASPBERRY};

    final boolean dark;
    final int ink, soft, alert, top, mist, glass, field;
    final float dp;
    final Typeface face;
    private final Context context;

    Look(Context c, boolean dark) {
        context = c;
        this.dark = dark;
        dp = c.getResources().getDisplayMetrics().density;
        face = Typeface.createFromAsset(c.getAssets(), "VarelaRound-Regular.ttf");
        ink = dark ? 0xFFE4F1F2 : 0xFF12343B;
        soft = dark ? 0xFF9AB8BE : 0xFF46656C;
        alert = dark ? 0xFFFF96A0 : 0xFFA82434;
        top = dark ? 0xFF113039 : 0xFFEEF5F5;
        mist = dark ? 0xFF0A2027 : 0xFFDCE9EA;
        glass = dark ? 0xFF143842 : 0xFFF3F8F8;
        field = dark ? 0x50000000 : 0xBEFFFFFF;
    }

    int px(float n) {
        return Math.round(n * dp);
    }

    /** White light on glass; night glass catches much less of it. */
    int shine(int alpha) {
        return Color.argb((int) (alpha * (dark ? 0.28f : 1f)), 255, 255, 255);
    }

    static int fade(int color, float k) {
        return color & 0xFFFFFF | Math.round(Color.alpha(color) * k) << 24;
    }

    static int mix(int a, int b, float t) {
        return Color.rgb(Math.round(Color.red(a) + (Color.red(b) - Color.red(a)) * t),
                Math.round(Color.green(a) + (Color.green(b) - Color.green(a)) * t),
                Math.round(Color.blue(a) + (Color.blue(b) - Color.blue(a)) * t));
    }

    TextView text(String s, float size, int color) {
        TextView v = new TextView(context);
        style(v, size, color);
        v.setText(s);
        return v;
    }

    void style(TextView v, float size, int color) {
        v.setTypeface(face);
        v.setTextSize(size);
        v.setTextColor(color);
        v.setIncludeFontPadding(false);
    }

    GradientDrawable round(int color, float radius) {
        GradientDrawable d = new GradientDrawable();
        d.setColor(color);
        d.setCornerRadius(radius * dp);
        return d;
    }

    Button button(String s, boolean solid, View.OnClickListener click) {
        Button b = new Button(context);
        style(b, solid ? 16 : 15, solid ? (dark ? 0xFF0C262D : Color.WHITE) : ink);
        b.setText(s);
        b.setAllCaps(false);
        b.setStateListAnimator(null);
        b.setGravity(Gravity.CENTER);
        b.setMinWidth(0);
        b.setMinimumWidth(0);
        b.setMinHeight(px(48));
        b.setMinimumHeight(px(48));
        b.setPadding(px(20), 0, px(20), 0);
        b.setBackground(new RippleDrawable(ColorStateList.valueOf(0x330A8EA0), round(solid ? ink : shine(dark ? 170 : 215), 24), round(-1, 24)));
        b.setOnClickListener(click);
        return b;
    }

    static void enable(View v, boolean on) {
        if (v.isEnabled() == on) return;
        v.setEnabled(on);
        v.setAlpha(on ? 1f : 0.45f);
    }
}
