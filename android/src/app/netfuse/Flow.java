package app.netfuse;

import android.content.Context;
import android.graphics.SurfaceTexture;
import android.opengl.EGL14;
import android.opengl.EGLConfig;
import android.opengl.EGLContext;
import android.opengl.EGLDisplay;
import android.opengl.EGLSurface;
import android.opengl.GLES20;
import android.os.Handler;
import android.os.HandlerThread;
import android.os.SystemClock;
import android.util.Log;
import android.view.Choreographer;
import android.view.TextureView;
import java.io.ByteArrayOutputStream;
import java.io.IOException;
import java.io.InputStream;
import java.nio.ByteBuffer;
import java.nio.ByteOrder;
import java.nio.FloatBuffer;

/**
 * The liquid: two streams that meet and fill a vessel. This decides how much
 * flows and how fast; assets/liquid.frag draws it. Matches src/flow.rs.
 * A TextureView, because a GLSurfaceView is black until its first frame.
 */
final class Flow extends TextureView implements TextureView.SurfaceTextureListener {
    /** How full the vessel looks with nothing in progress. */
    static final float REST = 0.10f;
    /** Left to right: mobile data, then Wi-Fi. */
    private static final int[] ORDER = {Core.MOBILE, Core.WIFI};

    /** Moves like a weight on a spring, so liquid overshoots a little. */
    private static final class Spring {
        float at, speed;

        void step(float to, float stiff, float dt) {
            float damping = 1.5f * (float) Math.sqrt(stiff);
            for (int i = 0; i < 4; i++) { // small steps stay stable after a slow frame
                speed += ((to - at) * stiff - speed * damping) * dt / 4;
                at += speed * dt / 4;
            }
            if (Math.abs(to - at) < 0.001f && Math.abs(speed) < 0.001f) rest(to);
        }

        void rest(float to) {
            at = to;
            speed = 0;
        }
    }

    private final Look look;
    private final float top, vesselTop, vesselBottom;
    private final boolean still = !Parts.motion();

    /** Draws on its own thread, which lives as long as the surface. */
    private Handler drawer;
    private volatile boolean asked;
    private EGLDisplay display;
    private EGLContext context;
    private EGLSurface surface;

    // Set from the screen's thread, read while drawing. Guarded by this.
    private final float[] wide = new float[2], share = new float[2];
    private float fill, cut = 0.5f;
    private boolean known = true, flowing;

    // Only used while drawing.
    private final Spring[] widths = {new Spring(), new Spring()};
    private final Spring level = new Spring(), middle = new Spring(), waves = new Spring();
    private final float[] phase = new float[2];
    private float clock;
    private boolean started;
    private long last;
    private int program, width, height;
    private final FloatBuffer corners = ByteBuffer.allocateDirect(24).order(ByteOrder.nativeOrder()).asFloatBuffer();

    /** Heights are in dp from the top of this view. */
    Flow(Context c, Look look, float top, float vesselTop, float vesselBottom) {
        super(c);
        this.look = look;
        this.top = top;
        this.vesselTop = vesselTop;
        this.vesselBottom = vesselBottom;
        corners.put(new float[] {-1, -1, 3, -1, -1, 3}).position(0);
        setSurfaceTextureListener(this);
        setImportantForAccessibility(IMPORTANT_FOR_ACCESSIBILITY_NO);
    }

    /**
     * speeds and on are by link. fill is 0 to 1; fromPhone is how much of it
     * came over mobile data, or -1 when that isn't known.
     */
    void set(double[] speeds, boolean[] on, float fill, float fromPhone) {
        double sum = speeds[0] + speeds[1];
        boolean same;
        synchronized (this) {
            float[] before = {wide[0], wide[1], share[0], share[1], this.fill, cut};
            for (int i = 0; i < 2; i++) {
                int link = ORDER[i];
                share[i] = sum > 0 && on[link] ? (float) (speeds[link] / sum) : 0;
                wide[i] = !on[link] ? 0 : share[i] > 0 ? 6 + 11 * (float) Math.sqrt(share[i]) : 3.5f;
            }
            flowing = sum > 0;
            this.fill = flowing ? Math.max(fill, REST) : fill;
            known = fromPhone >= 0;
            cut = known ? fromPhone : 1;
            same = java.util.Arrays.equals(before, new float[] {wide[0], wide[1], share[0], share[1], this.fill, cut});
        }
        if (!same) ask(); // nothing new, nothing to draw
    }

    private static float wrap(float n) {
        return n % 6283.185f;
    }

    @Override public void onSurfaceTextureAvailable(SurfaceTexture t, int w, int h) {
        HandlerThread thread = new HandlerThread("liquid");
        thread.start();
        Handler own = drawer = new Handler(thread.getLooper());
        own.post(() -> {
            try {
                open(t);
                resize(w, h);
            } catch (IOException | IllegalStateException e) {
                Log.w("DownDelta", "liquid: " + e.getMessage()); // everything else still works
                program = 0;
            }
        });
        asked = false;
        ask();
    }

    @Override public void onSurfaceTextureSizeChanged(SurfaceTexture t, int w, int h) {
        drawer.post(() -> resize(w, h));
        ask();
    }

    /** The thread lets go of the picture itself, once it has stopped using it. */
    @Override public boolean onSurfaceTextureDestroyed(SurfaceTexture t) {
        Handler own = drawer;
        drawer = null;
        own.post(() -> {
            close();
            t.release();
            own.getLooper().quit();
        });
        return false;
    }

    @Override public void onSurfaceTextureUpdated(SurfaceTexture t) {}

    /** Draws once, on the next refresh of the screen. */
    private void ask() {
        Handler own = drawer;
        if (own == null || asked) return;
        asked = true;
        own.post(() -> Choreographer.getInstance().postFrameCallback(n -> {
            asked = false;
            if (program == 0) return;
            draw();
            EGL14.eglSwapBuffers(display, surface);
        }));
    }

    private void open(SurfaceTexture t) throws IOException {
        int[] two = new int[2], found = new int[1];
        display = EGL14.eglGetDisplay(EGL14.EGL_DEFAULT_DISPLAY);
        EGL14.eglInitialize(display, two, 0, two, 1);
        EGLConfig[] config = new EGLConfig[1];
        int[] want = {EGL14.EGL_RENDERABLE_TYPE, EGL14.EGL_OPENGL_ES2_BIT, EGL14.EGL_RED_SIZE, 8, EGL14.EGL_GREEN_SIZE, 8, EGL14.EGL_BLUE_SIZE, 8, EGL14.EGL_ALPHA_SIZE, 8, EGL14.EGL_NONE};
        if (!EGL14.eglChooseConfig(display, want, 0, config, 0, 1, found, 0) || found[0] == 0) throw new IllegalStateException("no graphics mode");
        context = EGL14.eglCreateContext(display, config[0], EGL14.EGL_NO_CONTEXT, new int[] {EGL14.EGL_CONTEXT_CLIENT_VERSION, 2, EGL14.EGL_NONE}, 0);
        surface = EGL14.eglCreateWindowSurface(display, config[0], t, new int[] {EGL14.EGL_NONE}, 0);
        if (!EGL14.eglMakeCurrent(display, surface, surface, context)) throw new IllegalStateException("no drawing surface");
        try (InputStream in = getContext().getAssets().open("liquid.frag")) {
            ByteArrayOutputStream all = new ByteArrayOutputStream();
            byte[] b = new byte[8192];
            for (int n; (n = in.read(b)) > 0; ) all.write(b, 0, n);
            program = link("attribute vec2 a_at;\nvoid main() { gl_Position = vec4(a_at, 0.0, 1.0); }", all.toString("UTF-8"));
        }
    }

    private void close() {
        program = 0;
        EGL14.eglMakeCurrent(display, EGL14.EGL_NO_SURFACE, EGL14.EGL_NO_SURFACE, EGL14.EGL_NO_CONTEXT);
        if (surface != null) EGL14.eglDestroySurface(display, surface);
        if (context != null) EGL14.eglDestroyContext(display, context);
        surface = null;
        context = null;
    }

    private void resize(int w, int h) {
        width = w;
        height = h;
        GLES20.glViewport(0, 0, w, h);
    }

    private static int link(String vertex, String fragment) {
        int p = GLES20.glCreateProgram();
        int[] ok = new int[1], kinds = {GLES20.GL_VERTEX_SHADER, GLES20.GL_FRAGMENT_SHADER};
        String[] sources = {vertex, fragment};
        for (int i = 0; i < 2; i++) {
            int s = GLES20.glCreateShader(kinds[i]);
            GLES20.glShaderSource(s, sources[i]);
            GLES20.glCompileShader(s);
            GLES20.glGetShaderiv(s, GLES20.GL_COMPILE_STATUS, ok, 0);
            if (ok[0] == 0) throw new IllegalStateException(GLES20.glGetShaderInfoLog(s));
            GLES20.glAttachShader(p, s);
        }
        GLES20.glBindAttribLocation(p, 0, "a_at");
        GLES20.glLinkProgram(p);
        GLES20.glGetProgramiv(p, GLES20.GL_LINK_STATUS, ok, 0);
        if (ok[0] == 0) throw new IllegalStateException(GLES20.glGetProgramInfoLog(p));
        return p;
    }

    private int at(String name) {
        return GLES20.glGetUniformLocation(program, name);
    }

    private static void color(float[] to, int i, int c) {
        for (int k = 0; k < 3; k++) to[i * 3 + k] = (c >> (16 - 8 * k) & 255) / 255f;
    }

    private void draw() {
        float[] wide = new float[2], share = new float[2], ground = new float[3];
        float fill, cut;
        boolean known, flowing;
        synchronized (this) {
            System.arraycopy(this.wide, 0, wide, 0, 2);
            System.arraycopy(this.share, 0, share, 0, 2);
            fill = this.fill;
            cut = this.cut;
            known = this.known;
            flowing = this.flowing;
        }
        color(ground, 0, look.ground);
        GLES20.glClearColor(ground[0], ground[1], ground[2], 1);
        GLES20.glClear(GLES20.GL_COLOR_BUFFER_BIT);

        long now = SystemClock.uptimeMillis();
        float dt = Math.min(0.1f, (now - last) / 1000f);
        last = now;
        if (still || !started) {
            started = true;
            for (int i = 0; i < 2; i++) widths[i].rest(wide[i]);
            level.rest(fill);
            middle.rest(cut);
        } else {
            for (int i = 0; i < 2; i++) {
                widths[i].step(wide[i], 60, dt);
                if (share[i] > 0) phase[i] = wrap(phase[i] + dt * (90 + 130 * share[i]));
            }
            level.step(fill, 30, dt);
            middle.step(cut, 30, dt);
            waves.step(flowing ? 1 : 0, 8, dt);
            clock = wrap(clock + dt * Math.max(0, Math.min(1, waves.at)));
        }

        float w = width / look.dp, h = height / look.dp, side = Look.SIDE, slot = (w - 2 * side) / 3;
        float a = Math.max(0, widths[0].at), b = Math.max(0, widths[1].at);
        float[] streams = new float[16], tint = new float[12], tintLow = new float[12], pool = new float[9], poolLow = new float[9];
        // Streams end side by side, so the joined one is as wide as both.
        float[] first = {side + slot / 2, w / 2 - b, a, phase[0]}, second = {w - side - slot / 2, w / 2 + a, b, phase[1]};
        System.arraycopy(first, 0, streams, 0, 4);
        System.arraycopy(second, 0, streams, 4, 4);
        for (int i = 0; i < 2; i++) {
            int link = ORDER[i];
            color(tint, i, look.top[link]);
            color(tintLow, i, look.low[link]);
            color(pool, i * 2, known ? look.top[link] : look.soft);
            color(poolLow, i * 2, known ? look.low[link] : look.soft);
        }
        color(pool, 1, known ? look.top[Core.WIFI] : look.soft);
        color(poolLow, 1, known ? look.low[Core.WIFI] : look.soft);

        GLES20.glUseProgram(program);
        GLES20.glUniform3f(at("u_view"), 0, 0, look.dp);
        GLES20.glUniform2f(at("u_size"), w, h);
        GLES20.glUniform4f(at("u_vessel"), side, vesselTop, w - side, vesselBottom);
        GLES20.glUniform4f(at("u_state"), top, Math.max(0, Math.min(1.02f, level.at)), Math.max(0, waves.at), clock);
        GLES20.glUniform2f(at("u_cuts"), middle.at, middle.at);
        GLES20.glUniform4fv(at("u_stream"), 4, streams, 0);
        GLES20.glUniform3fv(at("u_tint"), 4, tint, 0);
        GLES20.glUniform3fv(at("u_tint_low"), 4, tintLow, 0);
        GLES20.glUniform3fv(at("u_pool"), 3, pool, 0);
        GLES20.glUniform3fv(at("u_pool_low"), 3, poolLow, 0);
        GLES20.glUniform1f(at("u_dark"), look.dark ? 1 : 0);
        GLES20.glUniform4f(at("u_ground"), ground[0], ground[1], ground[2], 1);
        GLES20.glEnableVertexAttribArray(0);
        GLES20.glVertexAttribPointer(0, 2, GLES20.GL_FLOAT, false, 0, corners);
        GLES20.glDrawArrays(GLES20.GL_TRIANGLES, 0, 3);

        boolean moving = flowing || level.speed != 0 || middle.speed != 0 || waves.speed != 0 || widths[0].speed != 0 || widths[1].speed != 0;
        if (moving && !still) ask();
    }
}
