package vioptra;

import android.content.Context;
import android.content.SharedPreferences;
import android.content.pm.PackageManager;

import org.json.JSONException;
import org.json.JSONObject;

import java.io.IOException;
import java.io.InputStream;
import java.net.HttpURLConnection;
import java.net.URL;
import java.nio.charset.StandardCharsets;

/**
 * Knows which versions there are: of this app, of the paired computer, which tells its own, and on
 * GitHub, asked only when someone presses the button. It installs nothing: an app that fetches and
 * installs apps looks harmful to Google Play Protect.
 */
final class Update {
    static final String PAGE = "https://github.com/hsiuter/Vioptra/releases/latest";

    private Update() {
    }

    static boolean valid(String version) {
        return version != null && version.matches("\\d{1,4}\\.\\d{1,4}\\.\\d{1,4}");
    }

    static boolean newer(String a, String b) {
        String[] x = a.split("\\."), y = b.split("\\.");
        for (int i = 0; i < 3; i++) {
            int d = Integer.parseInt(x[i]) - Integer.parseInt(y[i]);
            if (d != 0) {
                return d > 0;
            }
        }
        return false;
    }

    static String version(Context c) {
        try {
            return c.getPackageManager().getPackageInfo(c.getPackageName(), 0).versionName;
        } catch (PackageManager.NameNotFoundException e) {
            throw new IllegalStateException(e);
        }
    }

    private static SharedPreferences store(Context c) {
        return c.getSharedPreferences("update", Context.MODE_PRIVATE);
    }

    /** The version on the computer when it last connected, or null. */
    static String computer(Context c) {
        return store(c).getString("computer", null);
    }

    static void setComputer(Context c, String version) throws IOException {
        if (!valid(version)) {
            throw new IOException("bad version");
        }
        store(c).edit().putString("computer", version).apply();
    }

    /** For a new pairing, which may be with another computer. */
    static void forgetComputer(Context c) {
        store(c).edit().clear().apply();
    }

    /** Asks GitHub for the newest version. */
    static String latest() throws IOException {
        HttpURLConnection h = (HttpURLConnection) new URL(PAGE + "/download/latest.json").openConnection();
        h.setConnectTimeout(10000);
        h.setReadTimeout(10000);
        try (InputStream in = h.getInputStream()) {
            String v = new JSONObject(new String(in.readNBytes(1 << 16), StandardCharsets.UTF_8)).optString("version");
            if (!valid(v)) {
                throw new IOException("unexpected answer");
            }
            return v;
        } catch (JSONException e) {
            throw new IOException(e);
        } finally {
            h.disconnect();
        }
    }
}
