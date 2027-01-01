package vioptra;

import android.app.Notification;
import android.app.NotificationChannel;
import android.app.NotificationManager;
import android.app.PendingIntent;
import android.app.Service;
import android.content.Context;
import android.content.Intent;
import android.content.pm.ServiceInfo;
import android.graphics.drawable.Icon;
import android.hardware.camera2.CameraManager;
import android.net.wifi.WifiManager;
import android.os.Build;
import android.os.IBinder;
import android.os.PowerManager;
import android.util.Log;

import java.io.BufferedReader;
import java.io.DataInputStream;
import java.io.IOException;
import java.io.InputStreamReader;
import java.io.OutputStream;
import java.net.DatagramPacket;
import java.net.DatagramSocket;
import java.net.InetSocketAddress;
import java.net.ServerSocket;
import java.net.Socket;
import java.nio.ByteBuffer;
import java.nio.charset.StandardCharsets;
import java.security.GeneralSecurityException;
import java.security.MessageDigest;
import java.security.SecureRandom;
import java.util.Arrays;
import java.util.Map;
import java.util.concurrent.Semaphore;

import javax.net.ssl.SSLContext;
import javax.net.ssl.SSLSocket;

/**
 * Makes the camera reachable over Wi-Fi for the paired computer, also with the screen off.
 *
 * The computer finds the phone with a broadcast: "VIOQ" and the pairing id, answered by "VIOA", the
 * id, the TCP port and the model. It then connects with TLS 1.3. The certificate alone proves nothing,
 * so both sides show that they know the pairing secret:
 *   PC to phone: 32 random bytes; phone to PC: 32 random bytes and its proof; PC to phone: its proof.
 * After that comes one line of settings and the session described in Session, or only "pc=version",
 * answered by "ok", so that this app can tell when it is older. The computer first asks for the version of this app with "VIOV" and the
 * pairing id, answered by "VIOW", the id and the version; apps before 0.3.0 stay silent.
 */
public final class LinkService extends Service {
    static final int PORT = 48129;
    private static final String TAG = "vioptra", STOP = "stop";
    /** The computer sends something every second. */
    private static final int SILENCE = 4000;

    static volatile LinkService running;
    volatile boolean live;

    private final Semaphore strangers = new Semaphore(4);
    private final Object turn = new Object();
    private Pairing pairing;
    private byte[] certificate;
    private SSLContext tls;
    private DatagramSocket finder;
    private ServerSocket server;
    private PowerManager.WakeLock awake;
    private WifiManager.WifiLock fast;
    private WifiManager.MulticastLock hearing;
    private volatile Session current;

    @Override
    public IBinder onBind(Intent i) {
        return null;
    }

    @Override
    public int onStartCommand(Intent i, int flags, int id) {
        if (i != null && STOP.equals(i.getAction())) {
            stopSelf();
            return START_NOT_STICKY;
        }
        if (running != null) {
            return START_NOT_STICKY;
        }
        pairing = Pairing.load(this);
        try {
            getSystemService(NotificationManager.class).createNotificationChannel(
                    new NotificationChannel("link", getString(R.string.channel), NotificationManager.IMPORTANCE_LOW));
            startForeground(1, notification(), ServiceInfo.FOREGROUND_SERVICE_TYPE_CAMERA);
            if (pairing == null) {
                throw new IllegalStateException("not paired");
            }
            certificate = Pairing.certificate();
            tls = Pairing.tls();
            server = new ServerSocket();
            server.setReuseAddress(true);
            server.bind(new InetSocketAddress(PORT));
            finder = new DatagramSocket(null);
            finder.setReuseAddress(true);
            finder.bind(new InetSocketAddress(PORT));
        } catch (Exception e) {
            Log.e(TAG, "cannot start", e);
            stopSelf();
            return START_NOT_STICKY;
        }
        running = this;
        awake = getSystemService(PowerManager.class).newWakeLock(PowerManager.PARTIAL_WAKE_LOCK, "vioptra:link");
        awake.acquire();
        WifiManager wifi = getSystemService(WifiManager.class);
        fast = wifi.createWifiLock(WifiManager.WIFI_MODE_FULL_LOW_LATENCY, "vioptra");
        fast.acquire();
        hearing = wifi.createMulticastLock("vioptra");
        hearing.acquire();
        new Thread(this::answer, "finder").start();
        new Thread(this::accept, "server").start();
        return START_NOT_STICKY; // the camera may only be started from the screen
    }

    @Override
    public void onDestroy() {
        running = null;
        try {
            if (finder != null) {
                finder.close();
            }
            if (server != null) {
                server.close();
            }
        } catch (IOException e) {
            // closing is all that matters
        }
        Session s = current;
        if (s != null) {
            s.end();
        }
        if (awake != null) {
            awake.release();
            fast.release();
            hearing.release();
        }
    }

    private Notification notification() {
        PendingIntent open = PendingIntent.getActivity(this, 0, new Intent(this, MainActivity.class), PendingIntent.FLAG_IMMUTABLE);
        PendingIntent stop = PendingIntent.getService(this, 1, new Intent(this, LinkService.class).setAction(STOP), PendingIntent.FLAG_IMMUTABLE);
        return new Notification.Builder(this, "link")
                .setSmallIcon(R.drawable.small)
                .setContentTitle(getString(live ? R.string.live : R.string.ready))
                .setContentIntent(open)
                .setOngoing(true)
                .setForegroundServiceBehavior(Notification.FOREGROUND_SERVICE_IMMEDIATE)
                .addAction(new Notification.Action.Builder((Icon) null, getString(R.string.stop), stop).build())
                .build();
    }

    private void show(boolean live) {
        this.live = live;
        if (running == this) {
            getSystemService(NotificationManager.class).notify(1, notification());
        }
    }

    private void answer() {
        byte[] buf = new byte[64];
        while (!finder.isClosed()) {
            try {
                DatagramPacket p = new DatagramPacket(buf, buf.length);
                p.setLength(buf.length);
                finder.receive(p);
                byte[] id = pairing.id();
                if (Arrays.equals(ByteBuffer.allocate(12).put("VIOV".getBytes(StandardCharsets.US_ASCII)).put(id).array(), Arrays.copyOf(buf, p.getLength()))) {
                    byte[] version = Update.version(this).getBytes(StandardCharsets.US_ASCII);
                    byte[] w = ByteBuffer.allocate(12 + version.length).put("VIOW".getBytes(StandardCharsets.US_ASCII)).put(id).put(version).array();
                    finder.send(new DatagramPacket(w, w.length, p.getSocketAddress()));
                    continue;
                }
                ByteBuffer q = ByteBuffer.allocate(12).put("VIOQ".getBytes(StandardCharsets.US_ASCII)).put(id);
                if (Arrays.equals(q.array(), Arrays.copyOf(buf, p.getLength()))) {
                    byte[] model = Build.MODEL.getBytes(StandardCharsets.UTF_8);
                    ByteBuffer a = ByteBuffer.allocate(14 + model.length).put(q.array()).putShort((short) PORT).put(model);
                    a.put(3, (byte) 'A');
                    finder.send(new DatagramPacket(a.array(), a.capacity(), p.getSocketAddress()));
                }
            } catch (IOException | GeneralSecurityException e) {
                if (!finder.isClosed()) {
                    Log.w(TAG, "finder: " + e);
                    pause();
                }
            }
        }
    }

    private void accept() {
        while (!server.isClosed()) {
            try {
                Socket raw = server.accept();
                if (strangers.tryAcquire()) {
                    new Thread(() -> greet(raw), "link").start();
                } else {
                    raw.close();
                }
            } catch (IOException e) {
                if (!server.isClosed()) {
                    Log.w(TAG, "server: " + e);
                    pause();
                }
            }
        }
    }

    private static void pause() {
        try {
            Thread.sleep(500);
        } catch (InterruptedException e) {
            Thread.currentThread().interrupt();
        }
    }

    private void greet(Socket raw) {
        try (raw) {
            BufferedReader in;
            SSLSocket s;
            Map<String, String> wanted;
            try {
                raw.setTcpNoDelay(true);
                raw.setSoTimeout(SILENCE);
                s = (SSLSocket) tls.getSocketFactory().createSocket(raw, null, raw.getPort(), true);
                s.setUseClientMode(false);
                s.setEnabledProtocols(new String[]{"TLSv1.3"});
                s.setSoTimeout(SILENCE);
                s.startHandshake();
                byte[] theirs = new byte[32], ours = new byte[32], proof = new byte[32];
                DataInputStream d = new DataInputStream(s.getInputStream());
                d.readFully(theirs);
                new SecureRandom().nextBytes(ours);
                s.getOutputStream().write(ByteBuffer.allocate(64).put(ours).put(pairing.proof("phone", theirs, ours, certificate)).array());
                d.readFully(proof);
                if (!MessageDigest.isEqual(proof, pairing.proof("pc", theirs, ours, certificate))) {
                    throw new IOException("a computer without the pairing secret tried to connect");
                }
                in = new BufferedReader(new InputStreamReader(d, StandardCharsets.UTF_8));
                String line = in.readLine();
                if (line == null) {
                    return; // only checked the pairing
                }
                wanted = Session.parse(line);
                if (wanted.containsKey("pc")) {
                    Update.setComputer(this, wanted.get("pc"));
                    s.getOutputStream().write("ok\n".getBytes(StandardCharsets.US_ASCII));
                    return;
                }
            } finally {
                strangers.release();
            }
            stream(in, s.getOutputStream(), raw, wanted);
        } catch (IOException | GeneralSecurityException | RuntimeException e) {
            Log.w(TAG, "link: " + e);
        }
    }

    /** One at a time; a newcomer replaces a connection that may have died unnoticed. */
    private void stream(BufferedReader in, OutputStream out, Socket raw, Map<String, String> wanted) {
        Session mine = new Session(in, out, raw);
        Session old = current;
        current = mine;
        if (old != null) {
            old.end();
        }
        synchronized (turn) {
            if (current != mine || running != this) {
                return;
            }
            show(true);
            String problem = mine.run((CameraManager) getSystemService(Context.CAMERA_SERVICE), wanted);
            if (problem != null) {
                Log.w(TAG, "session: " + problem);
            }
            show(false);
        }
    }
}
