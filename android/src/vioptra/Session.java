package vioptra;

import android.hardware.camera2.CameraManager;
import android.media.MediaCodec;
import android.media.MediaCodecInfo;
import android.media.MediaCodecList;
import android.media.MediaFormat;
import android.os.Bundle;
import android.view.Surface;

import java.io.BufferedReader;
import java.io.Closeable;
import java.io.IOException;
import java.io.OutputStream;
import java.nio.ByteBuffer;
import java.nio.charset.StandardCharsets;
import java.util.HashMap;
import java.util.Map;

/**
 * Sends one lens to the PC until either side ends the connection.
 *
 * To the PC: "VIOP1", then packets of [type u8][pts microseconds u56][length u32][data].
 * From the PC: lines of key=value settings; empty lines only show that it is still there.
 */
final class Session {
    static final int INFO = 0, SETUP = 1, FRAME = 2, STATUS = 3, ERROR = 4;
    /** Starts an error that another size or frame rate may avoid; the PC then tries a lower one. */
    static final String FORMAT = "unsupported format: ";

    private final BufferedReader in;
    private final OutputStream out;
    private final Closeable link;
    private volatile boolean ended;

    /** Closing `link` must interrupt reads and writes in progress. */
    Session(BufferedReader in, OutputStream out, Closeable link) {
        this.in = in;
        this.out = out;
        this.link = link;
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

    void end() {
        ended = true;
        try {
            link.close();
        } catch (IOException e) {
            // it is gone either way
        }
    }

    /** Returns why the session failed, or null after a normal end. */
    String run(CameraManager manager, Map<String, String> o) {
        Camera camera = null;
        MediaCodec codec = null;
        Surface surface = null;
        String problem = null;
        try {
            out.write("VIOP1".getBytes(StandardCharsets.US_ASCII));
            int width = Integer.parseInt(o.get("width")), height = Integer.parseInt(o.get("height"));
            int fps = Integer.parseInt(o.get("fps"));
            camera = new Camera(manager, o.get("camera"), width, height, fps, this);
            MediaFormat f = MediaFormat.createVideoFormat(MediaFormat.MIMETYPE_VIDEO_HEVC, width, height);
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
            String encoderName = "hevc".equals(o.get("codec")) ? new MediaCodecList(MediaCodecList.REGULAR_CODECS).findEncoderForFormat(f) : null;
            boolean hevc = encoderName != null;
            if (!hevc) {
                f.setString(MediaFormat.KEY_MIME, MediaFormat.MIMETYPE_VIDEO_AVC);
            }
            send(INFO, 0, (camera.info() + " codec=" + (hevc ? "hevc" : "h264")).getBytes(StandardCharsets.UTF_8));
            camera.requireFormat();
            codec = hevc ? MediaCodec.createByCodecName(encoderName) : MediaCodec.createEncoderByType(MediaFormat.MIMETYPE_VIDEO_AVC);
            try {
                codec.configure(f, null, null, MediaCodec.CONFIGURE_FLAG_ENCODE);
                surface = codec.createInputSurface();
                codec.start();
            } catch (IllegalArgumentException | IllegalStateException e) {
                throw new IllegalStateException(FORMAT + "the encoder rejected it: " + e, e);
            }
            camera.set(o);
            camera.start(surface);

            Camera steered = camera;
            MediaCodec encoder = codec;
            new Thread(() -> listen(steered, encoder), "settings").start();
            encode(camera, codec);
        } catch (Exception e) {
            if (!ended) {
                problem = e.getMessage() == null ? e.toString() : e.getMessage();
                try {
                    send(ERROR, 0, problem.getBytes(StandardCharsets.UTF_8));
                } catch (IOException gone) {
                    // nobody left to tell
                }
            }
        } finally {
            end();
            if (camera != null) {
                camera.close();
            }
            if (codec != null) {
                codec.release();
            }
            if (surface != null) {
                surface.release();
            }
        }
        return problem;
    }

    private void listen(Camera camera, MediaCodec encoder) {
        try {
            for (String l; (l = in.readLine()) != null; ) {
                try {
                    Map<String, String> m = parse(l);
                    if (m.containsKey("bitrate")) {
                        Bundle b = new Bundle();
                        b.putInt(MediaCodec.PARAMETER_KEY_VIDEO_BITRATE, Integer.parseInt(m.get("bitrate")));
                        encoder.setParameters(b);
                    }
                    camera.set(m);
                } catch (RuntimeException e) {
                    System.out.println("bad setting: " + l + " (" + e + ")");
                }
            }
        } catch (IOException e) {
            // same as a normal close
        }
        end();
    }

    private void encode(Camera camera, MediaCodec codec) throws IOException {
        MediaCodec.BufferInfo b = new MediaCodec.BufferInfo();
        while (!ended) {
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
                send(setup ? SETUP : FRAME, b.presentationTimeUs, bytes);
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
