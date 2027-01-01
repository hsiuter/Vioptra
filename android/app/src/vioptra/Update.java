package vioptra;

import android.app.PendingIntent;
import android.content.BroadcastReceiver;
import android.content.Context;
import android.content.Intent;
import android.content.SharedPreferences;
import android.content.pm.PackageInfo;
import android.content.pm.PackageInstaller;
import android.content.pm.PackageManager;
import android.util.Log;

import org.json.JSONException;
import org.json.JSONObject;

import java.io.DataInputStream;
import java.io.File;
import java.io.FileOutputStream;
import java.io.IOException;
import java.io.InputStream;
import java.io.OutputStream;
import java.net.HttpURLConnection;
import java.net.URL;
import java.nio.charset.StandardCharsets;
import java.nio.file.Files;
import java.util.Map;

/**
 * Newer versions of this app. The paired computer holds the app that fits it and hands it over;
 * GitHub is only asked which version is the newest, and only when someone presses the button.
 * Android itself refuses an app that is not signed with our key.
 */
public final class Update extends BroadcastReceiver {
    private static final String TAG = "vioptra", LATEST = "https://github.com/hsiuter/Vioptra/releases/latest/download/latest.json";
    private static final int MOST = 32 << 20;

    /** Why the last installation failed, or null. */
    static volatile String problem;
    /** The version in the received file, or null; read again whenever the file changes. */
    private static String offered;
    private static long readAt = -1;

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

    private static PackageInfo own(Context c) {
        try {
            return c.getPackageManager().getPackageInfo(c.getPackageName(), 0);
        } catch (PackageManager.NameNotFoundException e) {
            throw new IllegalStateException(e);
        }
    }

    static String version(Context c) {
        return own(c).versionName;
    }

    private static SharedPreferences store(Context c) {
        return c.getSharedPreferences("update", Context.MODE_PRIVATE);
    }

    /** The version on the computer when it last connected, or null. */
    static String computer(Context c) {
        return store(c).getString("computer", null);
    }

    /** For a new pairing, which may be with another computer. */
    static void forgetComputer(Context c) {
        store(c).edit().clear().apply();
    }

    private static File file(Context c) {
        return new File(c.getFilesDir(), "update.apk");
    }

    /** The newer version that can be installed now, or null. */
    static synchronized String offered(Context c) {
        File f = file(c);
        if (f.lastModified() != readAt) {
            PackageInfo i = f.exists() ? c.getPackageManager().getPackageArchiveInfo(f.getPath(), 0) : null;
            boolean good = i != null && c.getPackageName().equals(i.packageName) && i.getLongVersionCode() > own(c).getLongVersionCode();
            offered = good ? i.versionName : null;
            if (!good) {
                f.delete(); // such as the one that was just installed
            }
            readAt = f.lastModified();
        }
        return offered;
    }

    /** The computer says "pc=version apk=length"; answers "app=version want=0 or 1", takes the file and says "ok". */
    static synchronized void receive(Context c, Map<String, String> said, DataInputStream in, OutputStream out) throws IOException {
        String pc = said.get("pc");
        int length = Integer.parseInt(said.getOrDefault("apk", "0"));
        if (!valid(pc) || length < 1 || length > MOST) {
            throw new IOException("bad offer");
        }
        store(c).edit().putString("computer", pc).apply();
        boolean want = newer(pc, version(c)) && !(pc.equals(offered(c)) && file(c).length() == length);
        out.write(("app=" + version(c) + " want=" + (want ? 1 : 0) + "\n").getBytes(StandardCharsets.US_ASCII));
        if (!want) {
            return;
        }
        byte[] apk = new byte[length];
        in.readFully(apk);
        File part = new File(c.getFilesDir(), "update.part");
        try (FileOutputStream f = new FileOutputStream(part)) {
            f.write(apk);
        }
        if (!part.renameTo(file(c))) {
            throw new IOException("cannot keep the update");
        }
        readAt = -1;
        out.write("ok\n".getBytes(StandardCharsets.US_ASCII));
    }

    /** Asks GitHub for the newest version. */
    static String latest() throws IOException {
        HttpURLConnection h = (HttpURLConnection) new URL(LATEST).openConnection();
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

    /** Hands the file to Android, which asks the owner and then replaces this app. */
    static void install(Context c) {
        problem = null;
        PackageInstaller all = c.getPackageManager().getPackageInstaller();
        PackageInstaller.SessionParams p = new PackageInstaller.SessionParams(PackageInstaller.SessionParams.MODE_FULL_INSTALL);
        p.setAppPackageName(c.getPackageName());
        try (PackageInstaller.Session s = all.openSession(all.createSession(p))) {
            File f = file(c);
            try (OutputStream out = s.openWrite("app", 0, f.length())) {
                Files.copy(f.toPath(), out);
                s.fsync(out);
            }
            // Android adds the outcome to this intent, so it has to be mutable.
            s.commit(PendingIntent.getBroadcast(c, 2, new Intent(c, Update.class),
                    PendingIntent.FLAG_UPDATE_CURRENT | PendingIntent.FLAG_MUTABLE).getIntentSender());
        } catch (IOException | RuntimeException e) {
            Log.w(TAG, "install", e);
            problem = String.valueOf(e.getMessage());
        }
    }

    /** The outcome of `install`. */
    @Override
    public void onReceive(Context c, Intent i) {
        int status = i.getIntExtra(PackageInstaller.EXTRA_STATUS, PackageInstaller.STATUS_FAILURE);
        if (status == PackageInstaller.STATUS_PENDING_USER_ACTION) {
            Intent ask = i.getParcelableExtra(Intent.EXTRA_INTENT);
            if (ask != null) {
                c.startActivity(ask.addFlags(Intent.FLAG_ACTIVITY_NEW_TASK));
            }
        } else if (status != PackageInstaller.STATUS_SUCCESS && status != PackageInstaller.STATUS_FAILURE_ABORTED) {
            problem = String.valueOf(i.getStringExtra(PackageInstaller.EXTRA_STATUS_MESSAGE));
        }
    }
}
