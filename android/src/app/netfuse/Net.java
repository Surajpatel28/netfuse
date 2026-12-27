package app.netfuse;

import android.content.Context;
import android.content.SharedPreferences;
import android.net.ConnectivityManager;
import android.net.Network;
import android.net.NetworkCapabilities;
import android.net.NetworkRequest;

/**
 * Keeps Wi-Fi and mobile data up at the same time. Android normally drops
 * mobile data once Wi-Fi connects, unless an app asks for it by name.
 */
final class Net {
    private static final int[] TRANSPORT = {NetworkCapabilities.TRANSPORT_WIFI, NetworkCapabilities.TRANSPORT_CELLULAR};
    private static final Net[] LINKS = {new Net(0), new Net(1)};
    private static ConnectivityManager manager;
    private static SharedPreferences prefs;
    private static int visible;
    private static boolean busy;

    private final int id;
    private ConnectivityManager.NetworkCallback request;
    private Network network;
    private boolean working;

    private Net(int id) {
        this.id = id;
    }

    static void init(Context c) {
        manager = (ConnectivityManager) c.getSystemService(Context.CONNECTIVITY_SERVICE);
        prefs = c.getSharedPreferences("links", Context.MODE_PRIVATE);
    }

    static boolean isOn(int link) {
        return prefs.getBoolean("on" + link, true);
    }

    static void setOn(int link, boolean on) {
        prefs.edit().putBoolean("on" + link, on).apply();
        apply();
    }

    /** Networks are only held while someone is looking or a download runs. */
    static void setVisible(boolean now) {
        // Counted, because a new screen can start before the old one stops.
        visible += now ? 1 : -1;
        apply();
    }

    static void setBusy(boolean now) {
        busy = now;
        apply();
    }

    /** False if connected but Android found no internet behind it. */
    static boolean works(int link) {
        synchronized (LINKS) {
            return LINKS[link].working;
        }
    }

    private static void apply() {
        synchronized (LINKS) {
            for (Net l : LINKS) l.hold(isOn(l.id) && (visible > 0 || busy));
        }
    }

    private void hold(boolean want) {
        if (want == (request != null)) return;
        if (!want) {
            manager.unregisterNetworkCallback(request);
            request = null;
            use(null);
            return;
        }
        request = new ConnectivityManager.NetworkCallback() {
            @Override public void onAvailable(Network n) {
                synchronized (LINKS) {
                    if (request == this) use(n);
                }
            }

            @Override public void onLost(Network n) {
                synchronized (LINKS) {
                    if (request == this && n.equals(network)) use(null);
                }
            }

            @Override public void onCapabilitiesChanged(Network n, NetworkCapabilities c) {
                synchronized (LINKS) {
                    if (request == this && n.equals(network)) working = c.hasCapability(NetworkCapabilities.NET_CAPABILITY_VALIDATED);
                }
            }
        };
        manager.requestNetwork(new NetworkRequest.Builder()
                .addCapability(NetworkCapabilities.NET_CAPABILITY_INTERNET)
                .addTransportType(TRANSPORT[id]).build(), request);
    }

    private void use(Network n) {
        network = n;
        working = n != null;
        Core.network(id, n == null ? 0 : n.getNetworkHandle());
    }
}
