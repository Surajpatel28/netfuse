package app.netfuse;

import android.animation.ValueAnimator;
import android.content.Context;
import android.graphics.Canvas;
import android.graphics.Color;
import android.graphics.LinearGradient;
import android.graphics.Matrix;
import android.graphics.Paint;
import android.graphics.Path;
import android.graphics.PathMeasure;
import android.graphics.RadialGradient;
import android.graphics.RectF;
import android.graphics.Shader;
import android.os.Build;
import android.os.SystemClock;
import android.view.MotionEvent;
import android.view.View;
import android.view.ViewConfiguration;
import android.widget.CompoundButton;
import android.widget.LinearLayout;

/** The hand-drawn pieces: tubes, tank, switch, vial and small icons. */
final class Parts {
    private Parts() {}

    static boolean motion() {
        return Build.VERSION.SDK_INT < 26 || ValueAnimator.areAnimatorsEnabled();
    }

    private static float seconds() {
        return SystemClock.uptimeMillis() % 3_600_000 / 1000f;
    }

    static Paint paint(int color) {
        Paint p = new Paint(Paint.ANTI_ALIAS_FLAG);
        p.setColor(color);
        return p;
    }

    static Paint line(int color, float width) {
        Paint p = paint(color);
        p.setStyle(Paint.Style.STROKE);
        p.setStrokeWidth(width);
        return p;
    }

    /** One glass tube per connection, joining above the tank. */
    static final class Streams extends View {
        private static final float TUBE = 26;
        private final Look look;
        private final float topDp;
        private final Tube[] tubes = new Tube[2];
        /** 0 is dry and 1 is full. */
        final float[] fill = {0, 0};
        final boolean[] on = {true, true};

        private final class Tube {
            final Path path = new Path(), wall = new Path(), glint = new Path();
            Paint glow;
            Shader liquid;
            float x, y;
        }

        /** Mobile data runs down the left side and Wi-Fi down the right. */
        Streams(Context c, Look look, float topDp) {
            super(c);
            this.look = look;
            this.topDp = topDp;
            setImportantForAccessibility(IMPORTANT_FOR_ACCESSIBILITY_NO);
        }

        @Override protected void onSizeChanged(int w, int h, int ow, int oh) {
            float dp = look.dp, side = 74 * dp;
            for (int i = 0; i < 2; i++) {
                Tube t = tubes[i] = new Tube();
                boolean left = i == Core.MOBILE;
                float x = left ? side : w - side, to = w / 2f + (left ? -1 : 1) * (TUBE / 2 + 1) * dp;
                float y = topDp * dp, end = h - 14 * dp, bend = (end - y) * 0.62f;
                t.x = x;
                t.y = y;
                t.path.moveTo(x, y);
                t.path.cubicTo(x, y + bend, to, end - bend, to, end);
                t.path.lineTo(to, h);
                line(0, TUBE * dp).getFillPath(t.path, t.wall);
                PathMeasure m = new PathMeasure(t.path, false);
                float[] p = new float[2], d = new float[2];
                for (int k = 0; k <= 48; k++) {
                    m.getPosTan(m.getLength() * k / 48, p, d);
                    float gx = p[0] + d[1] * 8.5f * dp, gy = p[1] - d[0] * 8.5f * dp;
                    if (k == 0) t.glint.moveTo(gx, gy);
                    else t.glint.lineTo(gx, gy);
                }
                int c = Look.LINK[i];
                t.glow = paint(-1);
                t.glow.setShader(new RadialGradient(x, y + 30 * dp, 145 * dp, new int[] {Look.fade(c, look.dark ? 0.32f : 0.26f), Look.fade(c, 0.1f), Look.fade(c, 0)}, new float[] {0, 0.5f, 1}, Shader.TileMode.CLAMP));
                int base = Look.mix(c, Color.WHITE, 0.08f);
                t.liquid = new LinearGradient(0, 0, 0, 74 * dp, new int[] {base, base, Look.mix(c, Color.WHITE, 0.42f), base, base}, new float[] {0, 0.3f, 0.5f, 0.7f, 1}, Shader.TileMode.REPEAT);
            }
        }

        @Override protected void onDraw(Canvas c) {
            float dp = look.dp;
            boolean moving = false;
            for (int i = 0; i < 2; i++) if (on[i]) c.drawCircle(tubes[i].x, tubes[i].y + 30 * dp, 145 * dp, tubes[i].glow);
            for (int i = 0; i < 2; i++) {
                Tube t = tubes[i];
                float k = on[i] ? 1 : 0.4f;
                c.drawPath(t.path, line(look.shine((int) (120 * k)), TUBE * dp));
                if (fill[i] > 0.01f) {
                    Paint p = line(-1, (4 + (TUBE - 9) * Math.min(1, fill[i])) * dp);
                    Matrix m = new Matrix();
                    m.setTranslate(0, motion() ? seconds() * (40 + 110 * Math.min(1, fill[i])) * dp % (74 * dp) : 0);
                    t.liquid.setLocalMatrix(m);
                    p.setShader(t.liquid);
                    c.drawPath(t.path, p);
                    moving = true;
                }
                c.drawPath(t.wall, line(Look.fade(look.ink, 0.2f * k), 1.2f * dp));
                c.drawPath(t.glint, line(look.shine((int) (190 * k)), 2 * dp));
            }
            if (moving && motion()) postInvalidateOnAnimation();
        }
    }

    /** A glass panel that fills with both colours as the file arrives. */
    static final class Tank extends LinearLayout {
        private final Look look;
        private final RectF box = new RectF();
        private final Path shape = new Path(), liquid = new Path();
        float level, share = 0.5f;
        boolean moving;

        Tank(Context c, Look look) {
            super(c);
            this.look = look;
            setOrientation(VERTICAL);
            setWillNotDraw(false);
        }

        @Override protected void onDraw(Canvas c) {
            float dp = look.dp, r = 24 * dp, w = getWidth(), h = getHeight();
            box.set(0.6f * dp, 0.6f * dp, w - 0.6f * dp, h - 0.6f * dp);
            c.drawRoundRect(box, r, r, paint(look.glass));
            if (level > 0) {
                shape.rewind();
                box.inset(2 * dp, 2 * dp);
                shape.addRoundRect(box, r - 2 * dp, r - 2 * dp, Path.Direction.CW);
                box.inset(-2 * dp, -2 * dp);
                float ph = moving && motion() ? seconds() * 2.2f : 0, surface = h - h * Math.min(1, level);
                liquid.rewind();
                liquid.moveTo(0, h);
                for (float x = 0; x <= w + 6 * dp; x += 6 * dp) {
                    float d = x / dp;
                    liquid.lineTo(x, surface + dp * (float) (Math.sin(d * 0.025 + ph) * 2.5 + Math.sin(d * 0.011 - ph * 0.7) * 1.5));
                }
                liquid.lineTo(w + 6 * dp, h);
                liquid.close();
                // Pale enough that text on top stays readable.
                int a = Look.mix(look.mist, Look.RASPBERRY, 0.42f), b = Look.mix(look.mist, Look.LAGOON, 0.42f);
                Paint p = paint(-1);
                p.setShader(new LinearGradient(w * (share - 0.12f), 0, w * (share + 0.12f), 0, share <= 0.01f ? b : a, share >= 0.99f ? a : b, Shader.TileMode.CLAMP));
                c.save();
                c.clipPath(shape);
                c.drawPath(liquid, p);
                c.drawPath(liquid, line(look.shine(200), 1.5f * dp));
                c.restore();
            }
            c.drawRoundRect(box, r, r, line(Look.fade(look.ink, 0.2f), 1.2f * dp));
            box.inset(2.2f * dp, 2.2f * dp);
            c.drawRoundRect(box, r - 2 * dp, r - 2 * dp, line(look.shine(210), 1.6f * dp));
            if (level > 0 && moving && motion()) postInvalidateOnAnimation();
        }
    }

    static final class Valve extends CompoundButton {
        private final Look look;
        private final int color;
        /** Where the knob is: 0 is off and 1 is on. */
        private float at;
        private float downX, downAt;
        private boolean dragging;

        Valve(Context c, Look look, int color, String label, boolean on) {
            super(c);
            this.look = look;
            this.color = color;
            setContentDescription(label);
            setChecked(on);
            at = on ? 1 : 0;
            setClickable(true);
            setFocusable(true);
        }

        @Override public CharSequence getAccessibilityClassName() {
            return "android.widget.Switch";
        }

        /** Without a built-in picture, Android doesn't know this needs redrawing. */
        @Override public void setChecked(boolean on) {
            super.setChecked(on);
            invalidate();
        }

        /** The knob follows a finger; anything shorter than a drag is a tap. */
        @Override public boolean onTouchEvent(MotionEvent e) {
            switch (e.getActionMasked()) {
                case MotionEvent.ACTION_DOWN:
                    downX = e.getX();
                    downAt = isChecked() ? 1 : 0;
                    dragging = false;
                    break;
                case MotionEvent.ACTION_MOVE:
                    if (!dragging && Math.abs(e.getX() - downX) > ViewConfiguration.get(getContext()).getScaledTouchSlop()) {
                        dragging = true;
                        downX = e.getX();
                        getParent().requestDisallowInterceptTouchEvent(true); // or the page would scroll
                        cancelTap(e);
                    }
                    if (dragging) {
                        at = Math.max(0, Math.min(1, downAt + (e.getX() - downX) / (24 * look.dp)));
                        invalidate();
                        return true;
                    }
                    break;
                case MotionEvent.ACTION_UP:
                    if (dragging) {
                        dragging = false;
                        setChecked(at > 0.5f);
                        return true;
                    }
                    break;
                case MotionEvent.ACTION_CANCEL:
                    dragging = false;
                    invalidate();
                    break;
                default:
            }
            return super.onTouchEvent(e);
        }

        private void cancelTap(MotionEvent e) {
            MotionEvent c = MotionEvent.obtain(e);
            c.setAction(MotionEvent.ACTION_CANCEL);
            super.onTouchEvent(c);
            c.recycle();
        }

        @Override protected void onMeasure(int w, int h) {
            setMeasuredDimension(look.px(64), look.px(48));
        }

        @Override protected void onDraw(Canvas c) {
            float dp = look.dp, cx = getWidth() / 2f, cy = getHeight() / 2f, to = isChecked() ? 1 : 0;
            if (dragging) to = at;
            else at = motion() && Math.abs(to - at) > 0.02f ? at + (to - at) * 0.3f : to;
            c.drawRoundRect(cx - 26 * dp, cy - 14 * dp, cx + 26 * dp, cy + 14 * dp, 14 * dp, 14 * dp, paint(Look.mix(look.dark ? 0xFF44646C : 0xFF9EB4B8, color, at)));
            c.drawCircle(cx + (at * 24 - 12) * dp, cy, 10.5f * dp, paint(-1));
            if (isFocused()) c.drawRoundRect(cx - 29 * dp, cy - 17 * dp, cx + 29 * dp, cy + 17 * dp, 17 * dp, 17 * dp, line(look.ink, 2 * dp));
            if (at != to) postInvalidateOnAnimation();
        }
    }

    /** A small vial showing how much of a file has arrived. */
    static final class Vial extends View {
        private final Look look;
        private float level;
        private int color;

        Vial(Context c, Look look) {
            super(c);
            this.look = look;
        }

        void set(float level, int color) {
            this.level = level;
            this.color = color;
            invalidate();
        }

        @Override protected void onDraw(Canvas c) {
            float d = look.dp, w = getWidth(), h = getHeight();
            c.drawRoundRect(0, 0, w, h, w / 2, w / 2, paint(look.shine(150)));
            if (level > 0) c.drawRoundRect(2 * d, h - 2 * d - Math.max(5 * d, (h - 4 * d) * Math.min(1, level)), w - 2 * d, h - 2 * d, 3 * d, 3 * d, paint(color));
            c.drawRoundRect(d / 2, d / 2, w - d / 2, h - d / 2, w / 2, w / 2, line(Look.fade(look.ink, 0.3f), d));
        }
    }

    enum Glyph {PAUSE, PLAY, OPEN, DOTS}

    static final class Icon extends View {
        private final Look look;
        private Glyph glyph = Glyph.DOTS;

        Icon(Context c, Look look) {
            super(c);
            this.look = look;
            android.util.TypedValue v = new android.util.TypedValue();
            c.getTheme().resolveAttribute(android.R.attr.selectableItemBackgroundBorderless, v, true);
            setBackgroundResource(v.resourceId);
            setFocusable(true);
        }

        void set(Glyph g, String label) {
            setContentDescription(label);
            if (g != glyph) invalidate();
            glyph = g;
        }

        @Override public CharSequence getAccessibilityClassName() {
            return "android.widget.Button";
        }

        @Override protected void onDraw(Canvas c) {
            float d = look.dp;
            c.translate(getWidth() / 2f, getHeight() / 2f);
            Paint p = paint(look.soft);
            Path t = new Path();
            switch (glyph) {
                case PAUSE:
                    c.drawRoundRect(-6 * d, -7 * d, -2 * d, 7 * d, d, d, p);
                    c.drawRoundRect(2 * d, -7 * d, 6 * d, 7 * d, d, d, p);
                    break;
                case PLAY:
                    t.moveTo(-5 * d, -7.5f * d);
                    t.lineTo(8 * d, 0);
                    t.lineTo(-5 * d, 7.5f * d);
                    t.close();
                    c.drawPath(t, p);
                    break;
                case OPEN:
                    c.drawRoundRect(-9 * d, -7 * d, 0, 0, 2 * d, 2 * d, p);
                    c.drawRoundRect(-9 * d, -4.5f * d, 9 * d, 7.5f * d, 2 * d, 2 * d, p);
                    break;
                default:
                    for (int i = -1; i < 2; i++) c.drawCircle(0, i * 6 * d, 2 * d, p);
            }
        }
    }
}
