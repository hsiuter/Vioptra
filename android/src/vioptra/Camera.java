package vioptra;

import android.annotation.SuppressLint;
import android.hardware.camera2.CameraAccessException;
import android.hardware.camera2.CameraCaptureSession;
import android.hardware.camera2.CameraCharacteristics;
import android.hardware.camera2.CameraConstrainedHighSpeedCaptureSession;
import android.hardware.camera2.CameraDevice;
import android.hardware.camera2.CameraManager;
import android.hardware.camera2.CaptureRequest;
import android.hardware.camera2.CaptureResult;
import android.hardware.camera2.TotalCaptureResult;
import android.hardware.camera2.params.ColorSpaceTransform;
import android.hardware.camera2.params.MeteringRectangle;
import android.hardware.camera2.params.OutputConfiguration;
import android.hardware.camera2.params.RggbChannelVector;
import android.hardware.camera2.params.SessionConfiguration;
import android.hardware.camera2.params.StreamConfigurationMap;
import android.media.MediaCodec;
import android.graphics.Rect;
import android.os.Build;
import android.os.Handler;
import android.os.HandlerThread;
import android.util.Range;
import android.util.Size;
import android.view.Surface;

import java.io.IOException;
import java.nio.charset.StandardCharsets;
import java.util.Arrays;
import java.util.Collections;
import java.util.HashMap;
import java.util.Locale;
import java.util.Map;
import java.util.concurrent.CountDownLatch;
import java.util.concurrent.TimeUnit;

/** One lens and its settings. Everything after start() happens on the camera thread. */
@SuppressLint("MissingPermission")
final class Camera {
    private final CameraManager manager;
    private final CameraCharacteristics about;
    private final String id;
    private final int fps;
    private final Range<Integer> highSpeed;
    private final boolean manualSensor;
    private final long minFrame;
    /** Why this lens cannot do what was asked, or null. */
    private final String unsupported;
    private final Session owner;
    private final HandlerThread thread = new HandlerThread("camera");
    private final Handler handler;
    private final Map<String, String> wanted = new HashMap<>();
    private volatile String failure;

    private boolean closed;
    private CameraDevice device;
    private CameraCaptureSession session;
    private CaptureRequest.Builder request;

    // What the phone last chose by itself; starting points when a control turns manual.
    private Integer autoIso;
    private Long autoShutter;
    private ColorSpaceTransform autoMatrix;
    private boolean waiting;
    private boolean manualFocus;
    private long reported;
    /** The spot the lens was last told to focus on, or null. */
    private String aimed;
    /** The lens has yet to be told to focus there. */
    private boolean aiming;
    private long opened;
    private final double shape;

    Camera(CameraManager manager, String asked, int width, int height, int fps, Session owner) throws Exception {
        this.fps = fps;
        shape = (double) width / height;
        this.owner = owner;
        this.manager = manager;
        id = known(manager, asked);
        about = manager.getCameraCharacteristics(id);
        Size size = new Size(width, height);
        StreamConfigurationMap map = about.get(CameraCharacteristics.SCALER_STREAM_CONFIGURATION_MAP);
        minFrame = map.getOutputMinFrameDuration(MediaCodec.class, size);
        boolean normal = normal(map, size, fps);
        highSpeed = normal ? null : fastRange(map, size, fps);
        unsupported = normal || highSpeed != null ? null : Session.FORMAT + "camera " + id + " cannot do " + size + " at " + fps + " fps";
        boolean sensor = false;
        for (int c : about.get(CameraCharacteristics.REQUEST_AVAILABLE_CAPABILITIES)) {
            sensor |= c == CameraCharacteristics.REQUEST_AVAILABLE_CAPABILITIES_MANUAL_SENSOR;
        }
        manualSensor = sensor && highSpeed == null;
        thread.start();
        handler = new Handler(thread.getLooper());
    }

    /** `asked`, or the main lens if this phone has no such lens, as after changing phones. */
    private static String known(CameraManager manager, String asked) throws CameraAccessException {
        String[] all = manager.getCameraIdList();
        if (all.length == 0 || Arrays.asList(all).contains(asked)) {
            return asked;
        }
        try {
            manager.getCameraCharacteristics(asked); // some phones have lenses that they do not list
            return asked;
        } catch (IllegalArgumentException | CameraAccessException e) {
            for (String lens : all) {
                Integer facing = manager.getCameraCharacteristics(lens).get(CameraCharacteristics.LENS_FACING);
                if (facing != null && facing == CameraCharacteristics.LENS_FACING_BACK) {
                    return lens;
                }
            }
            return all[0];
        }
    }

    /** Whether the ordinary mode, the one with manual settings, is fast enough. */
    private boolean normal(StreamConfigurationMap map, Size size, int fps) {
        // Android itself adjusts smaller sizes that a lens does not list.
        if (size.getWidth() > 1920 && !Arrays.asList(map.getOutputSizes(MediaCodec.class)).contains(size)) {
            return false;
        }
        if (map.getOutputMinFrameDuration(MediaCodec.class, size) > 1_100_000_000L / fps) {
            return false;
        }
        for (Range<Integer> r : about.get(CameraCharacteristics.CONTROL_AE_AVAILABLE_TARGET_FPS_RANGES)) {
            if (r.getUpper() >= fps) {
                return true;
            }
        }
        return false;
    }

    /** The slowest high-speed mode that is fast enough, or null. */
    private static Range<Integer> fastRange(StreamConfigurationMap map, Size size, int fps) {
        Range<Integer> best = null;
        if (!Arrays.asList(map.getHighSpeedVideoSizes()).contains(size)) {
            return null;
        }
        for (Range<Integer> r : map.getHighSpeedVideoFpsRangesFor(size)) {
            boolean fixed = r.getLower().equals(r.getUpper());
            if (fixed && r.getUpper() >= fps && (best == null || r.getUpper() < best.getUpper())) {
                best = r;
            }
        }
        return best;
    }

    void requireFormat() {
        if (unsupported != null) {
            throw new IllegalArgumentException(unsupported);
        }
    }

    /** The formats the PC offers that this lens can do. */
    private String formats() {
        StreamConfigurationMap map = about.get(CameraCharacteristics.SCALER_STREAM_CONFIGURATION_MAP);
        StringBuilder s = new StringBuilder();
        for (Size size : new Size[]{new Size(3840, 2160), new Size(1920, 1080), new Size(1280, 720)}) {
            for (int f : new int[]{30, 60}) {
                if (normal(map, size, f) || fastRange(map, size, f) != null) {
                    s.append(s.length() == 0 ? "" : ",").append(size).append('@').append(f);
                }
            }
        }
        return s.toString();
    }

    int sensorFps() {
        return highSpeed == null ? fps : highSpeed.getUpper();
    }

    /** What this lens can do, as key=value; manual ranges are missing when they do not apply. */
    String info() {
        StringBuilder s = new StringBuilder("camera=" + id + " sensor_fps=" + sensorFps() + " min_frame_ns=" + minFrame);
        if (manualSensor) {
            Range<Integer> iso = about.get(CameraCharacteristics.SENSOR_INFO_SENSITIVITY_RANGE);
            Range<Long> t = shutterRange();
            s.append(" iso=" + iso.getLower() + ".." + iso.getUpper());
            s.append(" shutter_ns=" + t.getLower() + ".." + t.getUpper());
            Float near = about.get(CameraCharacteristics.LENS_INFO_MINIMUM_FOCUS_DISTANCE);
            if (near != null && near > 0) {
                s.append(" focus=0.." + near);
            }
            if (about.get(CameraCharacteristics.SENSOR_COLOR_TRANSFORM1) != null) {
                s.append(" wb=2000..10000");
            }
        }
        Range<Integer> ev = about.get(CameraCharacteristics.CONTROL_AE_COMPENSATION_RANGE);
        float step = about.get(CameraCharacteristics.CONTROL_AE_COMPENSATION_STEP).floatValue();
        s.append(" ev=" + ev.getLower() * step + ".." + ev.getUpper() * step);
        Range<Float> zoom = about.get(CameraCharacteristics.CONTROL_ZOOM_RATIO_RANGE);
        if (zoom != null) {
            s.append(" zoom=" + zoom.getLower() + ".." + zoom.getUpper());
        }
        s.append(" lenses=").append(lenses());
        s.append(" formats=").append(formats());
        s.append(" android=").append(Build.VERSION.RELEASE.replace(' ', '_'));
        s.append(" maker=").append(Build.MANUFACTURER.replace(' ', '_'));
        s.append(" tap=" + (canAim() ? 1 : 0));
        s.append(" torch=" + (Boolean.TRUE.equals(about.get(CameraCharacteristics.FLASH_INFO_AVAILABLE)) ? 1 : 0));
        return s.toString();
    }

    /** Every lens as id/facing/focal length in 35 mm terms. */
    private String lenses() {
        StringBuilder s = new StringBuilder();
        try {
            for (String lens : manager.getCameraIdList()) {
                CameraCharacteristics c = manager.getCameraCharacteristics(lens);
                Integer facing = c.get(CameraCharacteristics.LENS_FACING);
                float[] focal = c.get(CameraCharacteristics.LENS_INFO_AVAILABLE_FOCAL_LENGTHS);
                android.util.SizeF sensor = c.get(CameraCharacteristics.SENSOR_INFO_PHYSICAL_SIZE);
                long mm = focal == null || focal.length == 0 || sensor == null ? 0
                        : Math.round(focal[0] * 43.27 / Math.hypot(sensor.getWidth(), sensor.getHeight()));
                s.append(s.length() == 0 ? "" : ",").append(lens).append('/')
                        .append(facing != null && facing == CameraCharacteristics.LENS_FACING_FRONT ? "front" : "back")
                        .append('/').append(mm);
            }
        } catch (CameraAccessException e) {
            // the list is only a convenience
        }
        return s.toString();
    }

    /** Longer exposures than one frame would silently lower the frame rate. */
    private Range<Long> shutterRange() {
        Range<Long> r = about.get(CameraCharacteristics.SENSOR_INFO_EXPOSURE_TIME_RANGE);
        return new Range<>(r.getLower(), Math.min(r.getUpper(), 1_000_000_000L / fps));
    }

    void check() {
        if (failure != null) {
            throw new IllegalStateException(failure);
        }
    }

    /** Waits until the lens is free, so that the next session can have it. */
    void close() {
        CountDownLatch done = new CountDownLatch(1);
        handler.post(() -> {
            closed = true;
            session = null;
            if (device != null) {
                device.close();
            }
            done.countDown();
        });
        try {
            done.await(3, TimeUnit.SECONDS);
        } catch (InterruptedException e) {
            Thread.currentThread().interrupt();
        }
        thread.quitSafely();
    }

    void start(Surface surface) throws CameraAccessException {
        manager.openCamera(id, new CameraDevice.StateCallback() {
            @Override
            public void onOpened(CameraDevice d) {
                device = d;
                if (closed) {
                    d.close();
                    return;
                }
                try {
                    configure(surface);
                } catch (IllegalArgumentException e) {
                    failure = Session.FORMAT + e.getMessage();
                } catch (CameraAccessException | RuntimeException e) {
                    failure = "camera setup: " + e;
                }
            }

            @Override
            public void onDisconnected(CameraDevice d) {
                device = d;
                failure = "another app took the camera";
            }

            @Override
            public void onError(CameraDevice d, int error) {
                device = d;
                failure = error == ERROR_CAMERA_IN_USE || error == ERROR_MAX_CAMERAS_IN_USE
                        ? "another app is using the camera" : "camera error " + error;
            }
        }, handler);
    }

    private void configure(Surface surface) throws CameraAccessException {
        int type = highSpeed != null ? SessionConfiguration.SESSION_HIGH_SPEED : SessionConfiguration.SESSION_REGULAR;
        request = device.createCaptureRequest(CameraDevice.TEMPLATE_RECORD);
        request.addTarget(surface);
        SessionConfiguration c = new SessionConfiguration(type, Collections.singletonList(new OutputConfiguration(surface)),
                handler::post, new CameraCaptureSession.StateCallback() {
            @Override
            public void onConfigured(CameraCaptureSession s) {
                if (closed) {
                    return;
                }
                session = s;
                opened = System.nanoTime();
                apply();
            }

            @Override
            public void onConfigureFailed(CameraCaptureSession s) {
                failure = Session.FORMAT + "the camera rejected this size and frame rate";
            }
        });
        device.createCaptureSession(c);
    }

    /** Merges settings; "auto" hands a control back to the phone. Unknown keys are ignored. */
    void set(Map<String, String> m) {
        for (String k : new String[]{"iso", "shutter", "focus", "wb", "ev", "zoom"}) {
            String v = m.get(k);
            if (v != null && !v.equals("auto") && !(k.equals("wb") && v.equals("lock"))) {
                Double.parseDouble(v); // reject the whole line before anything changes
            }
        }
        String point = m.get("point");
        if (point != null && !point.equals("off") && !point.matches("[01](\\.\\d+)?/[01](\\.\\d+)?")) {
            throw new IllegalArgumentException("bad point " + point);
        }
        Map<String, String> copy = new HashMap<>(m);
        handler.post(() -> {
            wanted.putAll(copy);
            if (session != null) {
                apply();
            }
        });
    }

    private Double number(String key) {
        String v = wanted.get(key);
        return v == null || v.equals("auto") || v.equals("lock") ? null : Double.valueOf(v);
    }

    private void apply() {
        try {
            waiting = false;
            CaptureRequest.Builder r = request;
            if (highSpeed != null) {
                r.set(CaptureRequest.CONTROL_AE_TARGET_FPS_RANGE, highSpeed);
            } else {
                r.set(CaptureRequest.CONTROL_AE_TARGET_FPS_RANGE, new Range<>(Math.min(fps, 30), Math.min(fps, 30)));
            }
            exposure(r);
            focus(r);
            whiteBalance(r);
            Double zoom = number("zoom");
            Range<Float> zooms = about.get(CameraCharacteristics.CONTROL_ZOOM_RATIO_RANGE);
            if (zooms != null) {
                r.set(CaptureRequest.CONTROL_ZOOM_RATIO, zooms.clamp(zoom == null ? 1f : zoom.floatValue()));
            }
            r.set(CaptureRequest.FLASH_MODE, "1".equals(wanted.get("torch"))
                    ? CaptureRequest.FLASH_MODE_TORCH : CaptureRequest.FLASH_MODE_OFF);
            if (highSpeed != null) {
                CameraConstrainedHighSpeedCaptureSession fast = (CameraConstrainedHighSpeedCaptureSession) session;
                fast.setRepeatingBurst(fast.createHighSpeedRequestList(r.build()), results, handler);
            } else {
                session.setRepeatingRequest(r.build(), results, handler);
            }
            reported = 0;
        } catch (CameraAccessException | RuntimeException e) {
            failure = "camera settings: " + e;
        }
    }

    private void exposure(CaptureRequest.Builder r) {
        Double iso = number("iso"), shutter = number("shutter"), ev = number("ev");
        boolean manual = manualSensor && (iso != null || shutter != null);
        if (manual && (iso == null && autoIso == null || shutter == null && autoShutter == null)) {
            waiting = true; // needs one automatic picture for the missing half
            manual = false;
        }
        r.set(CaptureRequest.CONTROL_AE_MODE, manual ? CaptureRequest.CONTROL_AE_MODE_OFF : CaptureRequest.CONTROL_AE_MODE_ON);
        if (manual) {
            r.set(CaptureRequest.SENSOR_SENSITIVITY, about.get(CameraCharacteristics.SENSOR_INFO_SENSITIVITY_RANGE)
                    .clamp(iso != null ? iso.intValue() : autoIso));
            r.set(CaptureRequest.SENSOR_EXPOSURE_TIME, shutterRange().clamp(shutter != null ? shutter.longValue() : autoShutter));
            r.set(CaptureRequest.SENSOR_FRAME_DURATION, 1_000_000_000L / fps);
        } else {
            double step = about.get(CameraCharacteristics.CONTROL_AE_COMPENSATION_STEP).doubleValue();
            int steps = ev == null || step == 0 ? 0 : (int) Math.round(ev / step);
            r.set(CaptureRequest.CONTROL_AE_EXPOSURE_COMPENSATION,
                    about.get(CameraCharacteristics.CONTROL_AE_COMPENSATION_RANGE).clamp(steps));
        }
    }

    private void focus(CaptureRequest.Builder r) {
        Double diopters = number("focus");
        Float near = about.get(CameraCharacteristics.LENS_INFO_MINIMUM_FOCUS_DISTANCE);
        String spot = diopters == null ? spot() : null;
        if (spot == null || !spot.equals(aimed)) {
            aiming = spot != null;
            aimed = spot;
        }
        r.set(CaptureRequest.CONTROL_AF_REGIONS, new MeteringRectangle[]{spot == null ? new MeteringRectangle(0, 0, 0, 0, 0) : around(spot)});
        if (diopters != null && manualSensor && near != null && near > 0) {
            r.set(CaptureRequest.CONTROL_AF_MODE, CaptureRequest.CONTROL_AF_MODE_OFF);
            float target = new Range<>(0f, near).clamp(diopters.floatValue());
            if (!manualFocus) {
                // Samsung ignores a distance equal to the last one requested, even though autofocus
                // has moved the lens since. Ask for a spot next to it first.
                manualFocus = true;
                target += target > near / 2 ? -0.3f : 0.3f;
                handler.postDelayed(() -> {
                    if (session != null) {
                        apply();
                    }
                }, 150);
            }
            r.set(CaptureRequest.LENS_FOCUS_DISTANCE, target);
        } else {
            manualFocus = false;
            r.set(CaptureRequest.CONTROL_AF_MODE, spot != null ? CaptureRequest.CONTROL_AF_MODE_AUTO : CaptureRequest.CONTROL_AF_MODE_CONTINUOUS_VIDEO);
        }
    }

    /** Whether this lens can focus on a chosen spot. */
    private boolean canAim() {
        Integer spots = about.get(CameraCharacteristics.CONTROL_MAX_REGIONS_AF);
        int[] modes = about.get(CameraCharacteristics.CONTROL_AF_AVAILABLE_MODES);
        return spots != null && spots > 0 && modes != null && Arrays.stream(modes).anyMatch(m -> m == CaptureRequest.CONTROL_AF_MODE_AUTO);
    }

    /** The wanted spot as "x/y" in the picture, or null. */
    private String spot() {
        String p = wanted.get("point");
        return p == null || p.equals("off") || !canAim() ? null : p;
    }

    /** A square around the spot, in the sensor's coordinates. Zoom needs no thought: Android counts within the zoomed picture. */
    private MeteringRectangle around(String spot) {
        Rect all = about.get(CameraCharacteristics.SENSOR_INFO_ACTIVE_ARRAY_SIZE);
        // The picture is the largest part of the sensor, in its middle, that has its shape.
        int w = (int) Math.min(all.width(), all.height() * shape), h = (int) Math.min(all.height(), all.width() / shape);
        String[] p = spot.split("/");
        int side = w / 10;
        int x = (all.width() - w) / 2 + (int) (w * Double.parseDouble(p[0])) - side / 2;
        int y = (all.height() - h) / 2 + (int) (h * Double.parseDouble(p[1])) - side / 2;
        return new MeteringRectangle(Math.max(0, Math.min(x, all.width() - side)), Math.max(0, Math.min(y, all.height() - side)),
                side, side, MeteringRectangle.METERING_WEIGHT_MAX);
    }

    /** Makes the lens focus once; it then stays there. */
    private void aim() {
        try {
            for (int trigger : new int[]{CaptureRequest.CONTROL_AF_TRIGGER_CANCEL, CaptureRequest.CONTROL_AF_TRIGGER_START}) {
                request.set(CaptureRequest.CONTROL_AF_TRIGGER, trigger);
                if (highSpeed != null) {
                    session.captureBurst(((CameraConstrainedHighSpeedCaptureSession) session).createHighSpeedRequestList(request.build()), null, handler);
                } else {
                    session.capture(request.build(), null, handler);
                }
            }
        } catch (CameraAccessException | RuntimeException e) {
            failure = "camera focus: " + e;
        } finally {
            request.set(CaptureRequest.CONTROL_AF_TRIGGER, CaptureRequest.CONTROL_AF_TRIGGER_IDLE);
        }
    }

    private void whiteBalance(CaptureRequest.Builder r) {
        Double kelvin = number("wb");
        RggbChannelVector gains = kelvin == null || !manualSensor ? null
                : Color.gains(about, new Range<>(2000.0, 10000.0).clamp(kelvin));
        if (gains != null && autoMatrix == null) {
            waiting = true;
            gains = null;
        }
        r.set(CaptureRequest.CONTROL_AWB_LOCK, "lock".equals(wanted.get("wb")));
        if (gains != null) {
            r.set(CaptureRequest.CONTROL_AWB_MODE, CaptureRequest.CONTROL_AWB_MODE_OFF);
            r.set(CaptureRequest.COLOR_CORRECTION_MODE, CaptureRequest.COLOR_CORRECTION_MODE_TRANSFORM_MATRIX);
            r.set(CaptureRequest.COLOR_CORRECTION_GAINS, gains);
            r.set(CaptureRequest.COLOR_CORRECTION_TRANSFORM, autoMatrix);
        } else {
            r.set(CaptureRequest.CONTROL_AWB_MODE, CaptureRequest.CONTROL_AWB_MODE_AUTO);
            r.set(CaptureRequest.COLOR_CORRECTION_MODE, CaptureRequest.COLOR_CORRECTION_MODE_FAST);
        }
    }

    private final CameraCaptureSession.CaptureCallback results = new CameraCaptureSession.CaptureCallback() {
        @Override
        public void onCaptureCompleted(CameraCaptureSession s, CaptureRequest q, TotalCaptureResult r) {
            Integer iso = r.get(CaptureResult.SENSOR_SENSITIVITY);
            Long shutter = r.get(CaptureResult.SENSOR_EXPOSURE_TIME);
            Integer ae = q.get(CaptureRequest.CONTROL_AE_MODE), awb = q.get(CaptureRequest.CONTROL_AWB_MODE);
            if (ae != null && ae != CaptureRequest.CONTROL_AE_MODE_OFF && iso != null && shutter != null) {
                autoIso = iso;
                autoShutter = shutter;
            }
            ColorSpaceTransform matrix = r.get(CaptureResult.COLOR_CORRECTION_TRANSFORM);
            if (awb != null && awb != CaptureRequest.CONTROL_AWB_MODE_OFF && matrix != null) {
                autoMatrix = matrix;
            }
            if (waiting && autoIso != null && autoMatrix != null) {
                apply();
            }
            long now = System.nanoTime();
            // Right after opening, the picture is still too dark to focus on.
            Integer light = r.get(CaptureResult.CONTROL_AE_STATE);
            boolean bright = light == null || light != CaptureResult.CONTROL_AE_STATE_SEARCHING && light != CaptureResult.CONTROL_AE_STATE_INACTIVE;
            if (aiming && session != null && (bright || now - opened > 1_500_000_000L)) {
                aiming = false;
                aim();
            }
            if (now - reported > 500_000_000L) {
                reported = now;
                RggbChannelVector g = r.get(CaptureResult.COLOR_CORRECTION_GAINS);
                String text = String.format(Locale.ROOT, "iso=%s shutter_ns=%s frame_ns=%s focus=%s gains=%s zoom=%s ae=%s af=%s awb=%s af_state=%s",
                        iso, shutter, r.get(CaptureResult.SENSOR_FRAME_DURATION), r.get(CaptureResult.LENS_FOCUS_DISTANCE),
                        g == null ? null : String.format(Locale.ROOT, "%.2f/%.2f", g.getRed() / g.getGreenEven(), g.getBlue() / g.getGreenEven()),
                        r.get(CaptureResult.CONTROL_ZOOM_RATIO), r.get(CaptureResult.CONTROL_AE_MODE),
                        r.get(CaptureResult.CONTROL_AF_MODE), r.get(CaptureResult.CONTROL_AWB_MODE), r.get(CaptureResult.CONTROL_AF_STATE));
                try {
                    owner.send(Session.STATUS, 0, text.getBytes(StandardCharsets.UTF_8));
                } catch (IOException e) {
                    // the reader thread ends the session
                }
            }
        }
    };
}
