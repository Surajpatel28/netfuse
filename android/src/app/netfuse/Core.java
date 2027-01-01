package app.netfuse;

import android.content.Context;
import android.os.Environment;
import java.io.File;
import org.json.JSONException;
import org.json.JSONObject;

/** The Rust engine. See src/android.rs. */
final class Core {
    static final int WIFI = 0, MOBILE = 1;
    private static boolean started;

    private static native void start(String stateFile, String downloads);
    /** Gives the engine a network to use for a link, or 0 to stop using it. */
    static native void network(int link, long handle);
    private static native void command(String json);
    private static native String snapshot();

    static synchronized void init(Context c) {
        if (started) return;
        System.loadLibrary("downdelta");
        File downloads = Environment.getExternalStoragePublicDirectory(Environment.DIRECTORY_DOWNLOADS);
        start(new File(c.getFilesDir(), "state.json").getPath(), downloads.getPath());
        Net.init(c.getApplicationContext());
        started = true;
    }

    static void send(String op, long id, String url) {
        try {
            command(new JSONObject().put("op", op).put("id", id).put("url", url).toString());
        } catch (JSONException e) {
            throw new IllegalStateException(e);
        }
    }

    static void setDark(boolean on) {
        command("{\"op\":\"dark\",\"on\":" + on + "}");
    }

    static void setMbps(boolean on) {
        command("{\"op\":\"unit\",\"mbps\":" + on + "}");
    }

    static JSONObject see() {
        try {
            return new JSONObject(snapshot());
        } catch (JSONException e) {
            throw new IllegalStateException(e);
        }
    }
}
