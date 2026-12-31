package vioptra;

import android.Manifest;
import android.app.Activity;
import android.content.Intent;
import android.content.pm.PackageManager;
import android.content.res.ColorStateList;
import android.graphics.SurfaceTexture;
import android.graphics.drawable.GradientDrawable;
import android.graphics.drawable.RippleDrawable;
import android.hardware.camera2.CameraAccessException;
import android.hardware.camera2.CameraManager;
import android.net.Uri;
import android.os.Bundle;
import android.os.Handler;
import android.os.Looper;
import android.provider.Settings;
import android.view.Gravity;
import android.view.TextureView;
import android.view.View;
import android.view.ViewGroup.LayoutParams;
import android.view.WindowInsets;
import android.widget.Button;
import android.widget.FrameLayout;
import android.widget.LinearLayout;
import android.widget.TextView;

/** One screen: what state the phone is in, and the one thing to do about it. */
public final class MainActivity extends Activity {
    private final Handler handler = new Handler(Looper.getMainLooper());
    private LinearLayout page, scan;
    private TextView title, help, scanHelp;
    private Button main, second;
    private TextureView view;
    private Scanner scanner;
    private Pairing pairing;
    private boolean asked;
    private int shown;

    @Override
    protected void onCreate(Bundle b) {
        super.onCreate(b);
        page = column();
        title = text(30, R.color.text);
        help = text(17, R.color.dim);
        main = button(R.color.accent, R.color.back);
        second = button(R.color.raised, R.color.text);
        page.addView(title);
        page.addView(help, margin(12, 32));
        page.addView(main, margin(0, 12));
        page.addView(second, margin(0, 0));

        scan = column();
        scanHelp = text(17, R.color.text);
        scanHelp.setText(R.string.scan_help);
        view = new TextureView(this);
        int w = getResources().getDisplayMetrics().widthPixels * 3 / 4;
        Button cancel = button(R.color.raised, R.color.text);
        cancel.setText(R.string.cancel);
        cancel.setOnClickListener(v -> stopScan());
        scan.addView(scanHelp, margin(0, 20));
        scan.addView(view, new LinearLayout.LayoutParams(w, w * Scanner.W / Scanner.H));
        scan.addView(cancel, margin(20, 0));
        scan.setVisibility(View.GONE);

        FrameLayout root = new FrameLayout(this);
        root.addView(page);
        root.addView(scan);
        root.setOnApplyWindowInsetsListener((v, i) -> {
            android.graphics.Insets s = i.getInsets(WindowInsets.Type.systemBars() | WindowInsets.Type.displayCutout());
            v.setPadding(s.left, s.top, s.right, s.bottom);
            return i;
        });
        setContentView(root);
    }

    private int dp(int n) {
        return Math.round(n * getResources().getDisplayMetrics().density);
    }

    private LinearLayout column() {
        LinearLayout l = new LinearLayout(this);
        l.setOrientation(LinearLayout.VERTICAL);
        l.setGravity(Gravity.CENTER);
        l.setPadding(dp(28), dp(16), dp(28), dp(16));
        return l;
    }

    private LinearLayout.LayoutParams margin(int top, int bottom) {
        LinearLayout.LayoutParams p = new LinearLayout.LayoutParams(LayoutParams.MATCH_PARENT, LayoutParams.WRAP_CONTENT);
        p.setMargins(0, dp(top), 0, dp(bottom));
        return p;
    }

    private TextView text(int size, int color) {
        TextView t = new TextView(this);
        t.setTextSize(size);
        t.setTextColor(getColor(color));
        t.setGravity(Gravity.CENTER);
        return t;
    }

    private Button button(int back, int text) {
        Button b = new Button(this);
        b.setTextSize(17);
        b.setAllCaps(false);
        b.setMinHeight(dp(54));
        paint(b, back, text);
        return b;
    }

    private void paint(Button b, int back, int text) {
        GradientDrawable d = new GradientDrawable();
        d.setColor(getColor(back));
        d.setCornerRadius(dp(10));
        b.setBackground(new RippleDrawable(ColorStateList.valueOf(0x33FFFFFF), d, null));
        b.setTextColor(getColor(text));
    }

    private boolean allowed() {
        return checkSelfPermission(Manifest.permission.CAMERA) == PackageManager.PERMISSION_GRANTED;
    }

    @Override
    protected void onResume() {
        super.onResume();
        pairing = Pairing.load(this);
        if (!allowed() && !asked) {
            asked = true;
            ask();
        } else if (allowed() && pairing != null) {
            turnOn();
        }
        refresh();
    }

    @Override
    protected void onPause() {
        super.onPause();
        handler.removeCallbacksAndMessages(null);
        stopScan();
    }

    private void ask() {
        requestPermissions(new String[]{Manifest.permission.CAMERA, Manifest.permission.POST_NOTIFICATIONS}, 1);
    }

    private void turnOn() {
        startForegroundService(new Intent(this, LinkService.class));
    }

    private void turnOff() {
        stopService(new Intent(this, LinkService.class));
    }

    private void refresh() {
        handler.removeCallbacksAndMessages(null);
        handler.postDelayed(this::refresh, 500);
        LinkService s = LinkService.running;
        second.setVisibility(View.GONE);
        if (!allowed()) {
            say(R.string.need_camera, getString(R.string.need_camera_help), R.string.allow, () -> {
                if (shouldShowRequestPermissionRationale(Manifest.permission.CAMERA)) {
                    ask();
                } else { // Android no longer shows its question
                    startActivity(new Intent(Settings.ACTION_APPLICATION_DETAILS_SETTINGS, Uri.fromParts("package", getPackageName(), null)));
                }
            });
        } else if (pairing == null) {
            say(R.string.unpaired, getString(R.string.unpaired_help), R.string.scan, this::startScan);
        } else {
            String pc = pairing.computer.isEmpty() ? getString(R.string.computer) : pairing.computer;
            if (s == null) {
                say(R.string.off, getString(R.string.off_help), R.string.start, this::turnOn);
            } else {
                say(s.live ? R.string.live : R.string.ready, getString(s.live ? R.string.live_help : R.string.ready_help, pc), R.string.stop, this::turnOff);
            }
            second.setVisibility(View.VISIBLE);
            second.setText(R.string.scan_again);
            second.setOnClickListener(v -> startScan());
        }
    }

    private void say(int what, String more, int action, Runnable run) {
        title.setText(what);
        help.setText(more);
        if (action != shown) {
            shown = action;
            boolean calm = action == R.string.stop;
            paint(main, calm ? R.color.raised : R.color.accent, calm ? R.color.text : R.color.back);
            main.setText(action);
        }
        main.setOnClickListener(v -> {
            run.run();
            refresh();
        });
    }

    private void startScan() {
        turnOff(); // it may be holding the camera
        page.setVisibility(View.GONE);
        scan.setVisibility(View.VISIBLE);
        scanHelp.setText(R.string.scan_help);
        view.setSurfaceTextureListener(new TextureView.SurfaceTextureListener() {
            @Override
            public void onSurfaceTextureAvailable(SurfaceTexture t, int w, int h) {
                openScanner(t);
            }

            @Override
            public void onSurfaceTextureSizeChanged(SurfaceTexture t, int w, int h) {
            }

            @Override
            public boolean onSurfaceTextureDestroyed(SurfaceTexture t) {
                return true;
            }

            @Override
            public void onSurfaceTextureUpdated(SurfaceTexture t) {
            }
        });
        if (view.isAvailable()) {
            openScanner(view.getSurfaceTexture());
        }
    }

    private void openScanner(SurfaceTexture t) {
        try {
            if (scanner == null) {
                scanner = new Scanner(getSystemService(CameraManager.class), t, code -> handler.post(() -> found(code)));
            }
        } catch (CameraAccessException | RuntimeException e) {
            scanHelp.setText(e.getMessage());
        }
    }

    private void found(String code) {
        if (scanner == null) {
            return;
        }
        Pairing p = Pairing.read(code);
        if (p == null) {
            scanHelp.setText(R.string.wrong_code);
            return;
        }
        p.save(this);
        pairing = p;
        stopScan();
        turnOn();
        refresh();
    }

    private void stopScan() {
        if (scanner != null) {
            scanner.close();
            scanner = null;
        }
        scan.setVisibility(View.GONE);
        page.setVisibility(View.VISIBLE);
    }
}
