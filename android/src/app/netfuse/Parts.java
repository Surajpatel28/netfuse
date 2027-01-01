package app.netfuse;

import android.animation.ValueAnimator;
import android.content.Context;
import android.graphics.Canvas;
import android.graphics.Paint;
import android.graphics.Path;
import android.os.Build;
import android.os.SystemClock;
import android.view.MotionEvent;
import android.view.View;
import android.view.ViewConfiguration;
import android.widget.CompoundButton;
import org.json.JSONArray;
import org.json.JSONObject;

/** The hand-drawn pieces: progress bar, switch and small icons. */
final class Parts {
    private Parts() {}

    static boolean motion() {
        return Build.VERSION.SDK_INT < 26 || ValueAnimator.areAnimatorsEnabled();
    }

    static Paint paint(int color) {
        Paint p = new Paint(Paint.ANTI_ALIAS_FLAG);
        p.setColor(color);
        return p;
    }

    /** A flat bar split by where the data came from. */
    static final class Bar extends View {
        private final Look look;
        private final float radius;
        private final int empty;
        private final int[] colors;
        /** Shares of the whole width: mobile data, Wi-Fi, not known. */
        private final float[] from = new float[3], to = new float[3], now = new float[3];
        private final Path shape = new Path();
        private long since;
        private boolean set;

        Bar(Context c, Look look, float radius, int empty) {
            super(c);
            this.look = look;
            this.radius = radius * look.dp;
            this.empty = empty;
            colors = new int[] {look.link[Core.MOBILE], look.link[Core.WIFI], look.soft};
            setImportantForAccessibility(IMPORTANT_FOR_ACCESSIBILITY_NO);
        }

        void set(float... parts) {
            if (java.util.Arrays.equals(parts, to)) return;
            System.arraycopy(now, 0, from, 0, 3);
            System.arraycopy(parts, 0, to, 0, 3);
            // The first values are simply there; later ones move into place.
            since = set ? SystemClock.uptimeMillis() : 0;
            set = true;
            invalidate();
        }

        /** Shows a file: who brought how much, or grey when that isn't known. */
        void file(JSONObject e) {
            double total = Math.max(1, e.optLong("total"));
            JSONArray got = e.optJSONArray("got");
            if (got == null) set(0, 0, (float) Math.min(1, e.optDouble("done") / total));
            else set((float) (got.optDouble(0) / total), (float) (got.optDouble(1) / total), 0);
        }

        @Override protected void onSizeChanged(int w, int h, int ow, int oh) {
            shape.rewind();
            shape.addRoundRect(0, 0, w, h, radius, radius, Path.Direction.CW);
        }

        @Override protected void onDraw(Canvas c) {
            float t = motion() ? Math.min(1, (SystemClock.uptimeMillis() - since) / (float) Look.EASE) : 1;
            float w = getWidth(), h = getHeight(), x = 0, end = 0;
            for (int i = 0; i < 3; i++) end += now[i] = from[i] + (to[i] - from[i]) * t;
            c.drawPath(shape, paint(empty));
            c.save();
            c.clipPath(shape);
            for (int i = 0; i < 3; i++) {
                float next = x + now[i] * w;
                boolean last = next >= Math.min(1, end) * w - 0.5f;
                if (next - x > 0.05f) {
                    // Rounded only where the whole coloured part ends.
                    if (last) c.drawRoundRect(x, 0, next, h, radius, radius, paint(colors[i]));
                    c.drawRect(x, 0, last ? Math.max(x, next - radius) : next, h, paint(colors[i]));
                }
                x = next;
            }
            c.restore();
            if (t < 1) postInvalidateOnAnimation();
        }
    }

    static final class Valve extends CompoundButton {
        private final Look look;
        private final int color;
        /** Where the knob is: 0 is off and 1 is on. */
        private float at;
        private float downX, downAt;
        private boolean dragging;
        private long drawn;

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
                        at = Math.max(0, Math.min(1, downAt + (e.getX() - downX) / ((Look.SWITCH_WIDTH - Look.SWITCH_HEIGHT) * look.dp)));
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
            setMeasuredDimension(look.px(Look.SWITCH_WIDTH), look.px(Look.TOUCH));
        }

        @Override protected void onDraw(Canvas c) {
            float dp = look.dp, w = getWidth(), cy = getHeight() / 2f, half = Look.SWITCH_HEIGHT / 2 * dp, to = isChecked() ? 1 : 0;
            long now = SystemClock.uptimeMillis();
            float step = (now - drawn) / (float) Look.EASE;
            if (step > 0.2f) step = 0.08f; // the first frame after a rest
            drawn = now;
            if (dragging) to = at;
            else at = !motion() || Math.abs(to - at) <= step ? to : at + Math.signum(to - at) * step;
            c.drawRoundRect(0, cy - half, w, cy + half, half, half, paint(Look.mix(look.off, color, at)));
            c.drawCircle(half + at * (w - 2 * half), cy, half - 4 * dp, paint(look.ground));
            if (isFocused()) {
                Paint p = paint(look.ink);
                p.setStyle(Paint.Style.STROKE);
                p.setStrokeWidth(2 * dp);
                c.drawRoundRect(dp, cy - half - 3 * dp, w - dp, cy + half + 3 * dp, half, half, p);
            }
            if (at != to) postInvalidateOnAnimation();
        }
    }

    enum Glyph {PAUSE, PLAY, OPEN, CLOSE, DOTS}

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
            Paint p = paint(look.ink);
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
                case CLOSE:
                    p.setStrokeWidth(2 * d);
                    p.setStrokeCap(Paint.Cap.ROUND);
                    c.drawLine(-5.5f * d, -5.5f * d, 5.5f * d, 5.5f * d, p);
                    c.drawLine(-5.5f * d, 5.5f * d, 5.5f * d, -5.5f * d, p);
                    break;
                case OPEN:
                    p.setStyle(Paint.Style.STROKE);
                    p.setStrokeWidth(1.7f * d);
                    p.setStrokeJoin(Paint.Join.ROUND);
                    t.moveTo(-9 * d, -7 * d);
                    t.lineTo(-3 * d, -7 * d);
                    t.lineTo(-0.5f * d, -4.5f * d);
                    t.lineTo(9 * d, -4.5f * d);
                    t.lineTo(9 * d, 7.5f * d);
                    t.lineTo(-9 * d, 7.5f * d);
                    t.close();
                    c.drawPath(t, p);
                    break;
                default:
                    for (int i = -1; i < 2; i++) c.drawCircle(0, i * 6 * d, 2 * d, p);
            }
        }
    }
}
