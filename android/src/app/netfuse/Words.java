package app.netfuse;

import java.util.Locale;
import org.json.JSONObject;

/** Turns numbers and states into short text. */
final class Words {
    private Words() {}

    static String f(String s, Object... a) {
        return String.format(Locale.US, s, a);
    }

    static String size(double bytes) {
        return bytes >= 1e9 ? f("%.2f GB", bytes / 1e9) : f("%.1f MB", bytes / 1e6);
    }

    static String unit(boolean mbps) {
        return mbps ? "Mbps" : "MB/s";
    }

    /** The number only, from bytes per second. Matches speed() in src/store.rs. */
    static String speed(double bytes, boolean mbps) {
        double n = mbps ? bytes * 8e-6 : bytes / 1e6;
        return f(!mbps && n >= 0.005 && n < 9.995 ? "%.2f" : "%.1f", n);
    }

    static String time(double seconds) {
        long s = Math.round(seconds);
        if (s < 60) return s + " sec";
        if (s < 3600) return s / 60 + " min " + s % 60 + " sec";
        return s / 3600 + " hr " + s % 3600 / 60 + " min";
    }

    static String percent(JSONObject e) {
        return f("%.0f%%", Math.floor(e.optDouble("done") / Math.max(1, e.optLong("total")) * 100));
    }

    /** Progress of the running download; speed is in bytes per second. */
    static String progress(JSONObject e, double speed) {
        double done = e.optDouble("done"), total = e.optDouble("total");
        if (total <= 0) return done > 0 ? size(done) + " so far" : "Contacting the server";
        String s = percent(e) + " of " + size(total);
        return speed > 20_000 && done < total ? s + ", about " + time((total - done) / speed) + " left" : s;
    }

    static String state(JSONObject e) {
        boolean known = e.optLong("total") > 0;
        switch (e.optString("state")) {
            case "waiting": return "Waiting";
            case "active": return known ? percent(e) + " of " + size(e.optDouble("total")) : "Starting";
            case "paused": return known ? "Paused at " + percent(e) : "Paused";
            case "cancelled": return "Cancelled";
            case "done": return size(e.optDouble("total"));
            default:
                String why = e.optString("why");
                if (why.contains("expired")) return known ? "Link expired at " + percent(e) : "Link expired";
                return "Stopped: " + why;
        }
    }
}
