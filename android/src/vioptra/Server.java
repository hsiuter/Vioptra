package vioptra;

import android.hardware.camera2.CaptureRequest;
import android.media.MediaCodec;
import android.media.MediaCodecInfo;
import android.media.MediaFormat;
import android.net.LocalServerSocket;
import android.net.LocalSocket;
import android.os.Looper;
import android.view.Surface;

import java.io.BufferedReader;
import java.io.IOException;
import java.io.InputStreamReader;
import java.io.OutputStream;
import java.nio.ByteBuffer;
import java.nio.charset.StandardCharsets;
import java.util.HashMap;
import java.util.Map;

/**
 * Runs on the phone through app_process, started over ADB; nothing is installed.
 *
 * One socket carries both directions. To the PC: "VIOP1", then packets of
 * [type u8][pts microseconds u56][length u32][data]. From the PC: lines of key=value settings.
 */
public final class Server {
    static final int INFO = 0, SETUP = 1, FRAME = 2, STATUS = 3;

    private final OutputStream out;

    private Server(OutputStream out) {
        this.out = out;
    }

    public static void main(String[] args) {
        int code = 0;
        try {
            Map<String, String> o = parse(String.join(" ", args));
            Looper.prepareMainLooper();
            run(o);
        } catch (Throwable t) {
            System.out.println("error: " + t);
            code = 1;
        }
        System.exit(code); // also ends the camera and binder threads
    }

    static Map<String, String> parse(String line) {
        Map<String, String> m = new HashMap<>();
        for (String s : line.trim().split("\\s+")) {
            int i = s.indexOf('=');
            if (i > 0) {
                m.put(s.substring(0, i), s.substring(i + 1));
            }
        }
        return m;
    }

    private static void run(Map<String, String> o) throws Exception {
        LocalSocket sock;
        try (LocalServerSocket listen = new LocalServerSocket(o.get("socket"))) {
            Thread giveUp = new Thread(() -> {
                try {
                    Thread.sleep(15000);
                    System.out.println("error: the PC did not connect");
                    System.exit(1);
                } catch (InterruptedException e) {
                    // connected
                }
            });
            giveUp.start();
            sock = listen.accept();
            giveUp.interrupt();
        }
        OutputStream out = sock.getOutputStream();
        out.write("VIOP1".getBytes(StandardCharsets.US_ASCII));
        Server server = new Server(out);

        int width = Integer.parseInt(o.get("width")), height = Integer.parseInt(o.get("height"));
        int fps = Integer.parseInt(o.get("fps"));
        Camera camera = new Camera(o.get("camera"), width, height, fps, server);
        server.send(INFO, 0, camera.info().getBytes(StandardCharsets.UTF_8));

        MediaFormat f = MediaFormat.createVideoFormat(MediaFormat.MIMETYPE_VIDEO_AVC, width, height);
        f.setInteger(MediaFormat.KEY_COLOR_FORMAT, MediaCodecInfo.CodecCapabilities.COLOR_FormatSurface);
        f.setInteger(MediaFormat.KEY_BIT_RATE, Integer.parseInt(o.get("bitrate")));
        f.setInteger(MediaFormat.KEY_FRAME_RATE, fps);
        f.setInteger(MediaFormat.KEY_I_FRAME_INTERVAL, 10);
        f.setInteger(MediaFormat.KEY_PRIORITY, 0);
        f.setInteger(MediaFormat.KEY_LATENCY, 1);
        f.setInteger(MediaFormat.KEY_MAX_B_FRAMES, 0);
        if (camera.sensorFps() > fps) {
            f.setFloat(MediaFormat.KEY_MAX_FPS_TO_ENCODER, fps * 16 / 15f); // exactly fps loses a few frames; the PC trims the surplus
        }
        MediaCodec codec = MediaCodec.createEncoderByType(MediaFormat.MIMETYPE_VIDEO_AVC);
        codec.configure(f, null, null, MediaCodec.CONFIGURE_FLAG_ENCODE);
        Surface surface = codec.createInputSurface();
        codec.start();
        camera.set(o);
        camera.start(surface);

        BufferedReader in = new BufferedReader(new InputStreamReader(sock.getInputStream(), StandardCharsets.UTF_8));
        Thread control = new Thread(() -> {
            try {
                for (String l; (l = in.readLine()) != null; ) {
                    try {
                        camera.set(parse(l));
                    } catch (RuntimeException e) {
                        System.out.println("bad setting: " + l + " (" + e + ")");
                    }
                }
            } catch (IOException e) {
                // same as a normal close
            }
            camera.close();
            System.exit(0);
        });
        control.start();

        MediaCodec.BufferInfo b = new MediaCodec.BufferInfo();
        while (true) {
            int i = codec.dequeueOutputBuffer(b, 200000);
            camera.check();
            if (i < 0) {
                continue;
            }
            if (b.size > 0) {
                ByteBuffer data = codec.getOutputBuffer(i);
                byte[] bytes = new byte[b.size];
                data.position(b.offset);
                data.get(bytes);
                boolean setup = (b.flags & MediaCodec.BUFFER_FLAG_CODEC_CONFIG) != 0;
                server.send(setup ? SETUP : FRAME, b.presentationTimeUs, bytes);
            }
            codec.releaseOutputBuffer(i, false);
        }
    }

    synchronized void send(int type, long pts, byte[] data) throws IOException {
        ByteBuffer p = ByteBuffer.allocate(12 + data.length);
        p.putLong((long) type << 56 | pts & 0xFFFFFFFFFFFFFFL).putInt(data.length).put(data);
        out.write(p.array());
    }
}
