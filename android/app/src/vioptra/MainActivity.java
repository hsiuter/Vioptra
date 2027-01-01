package vioptra;

import android.Manifest;
import android.app.Activity;
import android.app.AlertDialog;
import android.content.Intent;
import android.content.pm.PackageManager;
import android.content.res.ColorStateList;
import android.graphics.SurfaceTexture;
import android.graphics.drawable.GradientDrawable;
import android.graphics.drawable.RippleDrawable;
import android.hardware.camera2.CameraAccessException;
import android.hardware.camera2.CameraManager;
import android.net.Uri;
import android.os.Build;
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
import android.window.OnBackInvokedCallback;
import android.window.OnBackInvokedDispatcher;

import java.io.IOException;

/** One screen: what state the phone is in, and the one thing to do about it. */
public final class MainActivity extends Activity {
    private final Handler handler = new Handler(Looper.getMainLooper());
    private LinearLayout page, scan, settings;
    private TextView title, help, scanHelp, versions, news;
    private Button main, second, third, check, update;
    private TextureView view;
    private Scanner scanner;
    private Pairing pairing;
    private boolean asked;
    private int shown;
    private OnBackInvokedCallback back;
    /** What GitHub said when asked: a version, "" if it could not be reached, or null. */
    private String latest;
    private boolean checking;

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
        third = button(R.color.back, R.color.dim);
        third.setOnClickListener(v -> openSettings());
        page.addView(second, margin(0, 0));
        page.addView(third, margin(12, 0));

        settings = column();
        TextView name = text(30, R.color.text);
        name.setText(R.string.settings);
        versions = text(17, R.color.text);
        news = text(17, R.color.dim);
        check = button(R.color.raised, R.color.text);
        check.setText(R.string.check);
        check.setOnClickListener(v -> check());
        update = button(R.color.accent, R.color.back);
        update.setOnClickListener(v -> confirmUpdate());
        Button done = button(R.color.back, R.color.dim);
        done.setText(R.string.back);
        done.setOnClickListener(v -> closeSettings());
        settings.addView(name);
        settings.addView(versions, margin(20, 0));
        settings.addView(news, margin(20, 28));
        settings.addView(update, margin(0, 12));
        settings.addView(check, margin(0, 12));
        settings.addView(done, margin(0, 0));
        settings.setVisibility(View.GONE);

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
        root.addView(settings);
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
        String offered = Update.offered(this);
        third.setText(offered == null ? getString(R.string.settings) : getString(R.string.new_version, offered));
        third.setTextColor(getColor(offered == null ? R.color.dim : R.color.accent));
        if (settings.getVisibility() == View.VISIBLE) {
            fillSettings(offered);
        }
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

    private void openSettings() {
        latest = null;
        page.setVisibility(View.GONE);
        settings.setVisibility(View.VISIBLE);
        if (Build.VERSION.SDK_INT >= 33 && back == null) {
            back = this::closeSettings;
            getOnBackInvokedDispatcher().registerOnBackInvokedCallback(OnBackInvokedDispatcher.PRIORITY_DEFAULT, back);
        }
        refresh();
    }

    private void closeSettings() {
        settings.setVisibility(View.GONE);
        page.setVisibility(View.VISIBLE);
        if (Build.VERSION.SDK_INT >= 33 && back != null) {
            getOnBackInvokedDispatcher().unregisterOnBackInvokedCallback(back);
            back = null;
        }
    }

    @Override
    @SuppressWarnings("deprecation") // Android 12 has no other way
    public void onBackPressed() {
        if (settings.getVisibility() == View.VISIBLE) {
            closeSettings();
        } else {
            super.onBackPressed();
        }
    }

    private void fillSettings(String offered) {
        String own = Update.version(this), pc = Update.computer(this);
        String pcText = pc == null ? getString(R.string.pc_unknown) : pc;
        versions.setText(getString(R.string.versions, own, pcText));
        check.setEnabled(!checking);
        update.setVisibility(offered == null ? View.GONE : View.VISIBLE);
        if (offered != null) {
            update.setText(getString(R.string.update_to, offered));
        }
        boolean found = Update.valid(latest) && Update.newer(latest, own);
        String say;
        if (Update.problem != null) {
            say = getString(R.string.update_failed, Update.problem);
        } else if (checking) {
            say = getString(R.string.checking);
        } else if (found && (offered == null || Update.newer(latest, offered))) {
            say = pc != null && !Update.newer(latest, pc) ? getString(R.string.pc_connect, pc) : getString(R.string.pc_first, latest, pcText);
        } else if (offered != null) {
            say = getString(R.string.update_ready, offered);
        } else if (pc != null && Update.newer(own, pc)) {
            say = getString(R.string.pc_old, own);
        } else if (latest != null) {
            say = getString(latest.isEmpty() ? R.string.check_failed : R.string.newest);
        } else {
            say = getString(R.string.check_help);
        }
        news.setText(say);
    }

    private void check() {
        checking = true;
        Update.problem = null;
        refresh();
        new Thread(() -> {
            String v;
            try {
                v = Update.latest();
            } catch (IOException | RuntimeException e) {
                v = "";
            }
            String got = v;
            runOnUiThread(() -> {
                checking = false;
                latest = got;
            });
        }, "check").start();
    }

    /** The two programs have to fit together, so ask to look at the computer first. */
    private void confirmUpdate() {
        String offered = Update.offered(this), pc = Update.computer(this);
        if (offered == null) {
            return;
        }
        LinkService s = LinkService.running;
        String more = getString(R.string.confirm_help, offered, pc == null ? getString(R.string.pc_unknown) : pc)
                + (s != null && s.live ? "\n\n" + getString(R.string.interrupts) : "");
        new AlertDialog.Builder(this).setTitle(R.string.confirm).setMessage(more).setNegativeButton(R.string.cancel, null)
                .setPositiveButton(R.string.confirmed, (d, w) -> installUpdate()).show();
    }

    private void installUpdate() {
        if (getPackageManager().canRequestPackageInstalls()) {
            Update.install(this);
            return;
        }
        new AlertDialog.Builder(this).setTitle(R.string.need_install).setMessage(R.string.need_install_help).setNegativeButton(R.string.cancel, null)
                .setPositiveButton(R.string.open_settings, (d, w) -> startActivity(
                        new Intent(Settings.ACTION_MANAGE_UNKNOWN_APP_SOURCES, Uri.fromParts("package", getPackageName(), null)))).show();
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
        Update.forgetComputer(this);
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
        if (settings.getVisibility() != View.VISIBLE) {
            page.setVisibility(View.VISIBLE);
        }
    }
}
