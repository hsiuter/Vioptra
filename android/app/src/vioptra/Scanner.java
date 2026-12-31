package vioptra;

import android.annotation.SuppressLint;
import android.graphics.ImageFormat;
import android.graphics.SurfaceTexture;
import android.hardware.camera2.CameraAccessException;
import android.hardware.camera2.CameraCaptureSession;
import android.hardware.camera2.CameraCharacteristics;
import android.hardware.camera2.CameraDevice;
import android.hardware.camera2.CameraManager;
import android.hardware.camera2.CaptureRequest;
import android.hardware.camera2.params.OutputConfiguration;
import android.hardware.camera2.params.SessionConfiguration;
import android.media.Image;
import android.media.ImageReader;
import android.os.Handler;
import android.os.HandlerThread;
import android.util.Log;
import android.view.Surface;

import com.google.zxing.BinaryBitmap;
import com.google.zxing.PlanarYUVLuminanceSource;
import com.google.zxing.ReaderException;
import com.google.zxing.common.HybridBinarizer;
import com.google.zxing.qrcode.QRCodeReader;

import java.nio.ByteBuffer;
import java.util.Arrays;
import java.util.function.Consumer;

/** Shows the back camera and reports every QR code it sees, on its own thread. */
@SuppressLint("MissingPermission")
final class Scanner {
    static final int W = 1280, H = 720;

    private final HandlerThread thread = new HandlerThread("scanner");
    private final Handler handler;
    private final ImageReader reader = ImageReader.newInstance(W, H, ImageFormat.YUV_420_888, 2);
    private final Surface preview;
    private CameraDevice device;
    private boolean closed;

    Scanner(CameraManager manager, SurfaceTexture view, Consumer<String> found) throws CameraAccessException {
        view.setDefaultBufferSize(W, H);
        preview = new Surface(view);
        thread.start();
        handler = new Handler(thread.getLooper());
        reader.setOnImageAvailableListener(r -> {
            try (Image i = r.acquireLatestImage()) {
                String text = i == null || closed ? null : decode(i);
                if (text != null) {
                    found.accept(text);
                }
            }
        }, handler);
        String lens = manager.getCameraIdList()[0];
        for (String id : manager.getCameraIdList()) {
            Integer facing = manager.getCameraCharacteristics(id).get(CameraCharacteristics.LENS_FACING);
            if (facing != null && facing == CameraCharacteristics.LENS_FACING_BACK) {
                lens = id;
                break;
            }
        }
        manager.openCamera(lens, new CameraDevice.StateCallback() {
            @Override
            public void onOpened(CameraDevice d) {
                device = d;
                if (closed) {
                    d.close();
                    return;
                }
                try {
                    start();
                } catch (CameraAccessException | RuntimeException e) {
                    Log.w("vioptra", "scanner: " + e);
                }
            }

            @Override
            public void onDisconnected(CameraDevice d) {
                d.close();
            }

            @Override
            public void onError(CameraDevice d, int error) {
                Log.w("vioptra", "scanner: camera error " + error);
                d.close();
            }
        }, handler);
    }

    private void start() throws CameraAccessException {
        CaptureRequest.Builder r = device.createCaptureRequest(CameraDevice.TEMPLATE_PREVIEW);
        r.addTarget(preview);
        r.addTarget(reader.getSurface());
        r.set(CaptureRequest.CONTROL_AF_MODE, CaptureRequest.CONTROL_AF_MODE_CONTINUOUS_PICTURE);
        device.createCaptureSession(new SessionConfiguration(SessionConfiguration.SESSION_REGULAR,
                Arrays.asList(new OutputConfiguration(preview), new OutputConfiguration(reader.getSurface())),
                handler::post, new CameraCaptureSession.StateCallback() {
            @Override
            public void onConfigured(CameraCaptureSession s) {
                try {
                    if (!closed) {
                        s.setRepeatingRequest(r.build(), null, handler);
                    }
                } catch (CameraAccessException | IllegalStateException e) {
                    Log.w("vioptra", "scanner: " + e);
                }
            }

            @Override
            public void onConfigureFailed(CameraCaptureSession s) {
                Log.w("vioptra", "scanner: rejected");
            }
        }));
    }

    private static String decode(Image i) {
        Image.Plane y = i.getPlanes()[0];
        ByteBuffer b = y.getBuffer();
        int stride = y.getRowStride();
        byte[] luma = new byte[stride * i.getHeight()];
        b.get(luma, 0, Math.min(b.remaining(), luma.length));
        try {
            return new QRCodeReader().decode(new BinaryBitmap(new HybridBinarizer(new PlanarYUVLuminanceSource(
                    luma, stride, i.getHeight(), 0, 0, i.getWidth(), i.getHeight(), false)))).getText();
        } catch (ReaderException e) {
            return null; // no code in this picture
        }
    }

    void close() {
        handler.post(() -> {
            closed = true;
            if (device != null) {
                device.close();
            }
            reader.close();
            preview.release();
            thread.quitSafely();
        });
    }
}
